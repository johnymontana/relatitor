//! Read a corpus by its declared roles (#94, ADR-0030). Follow NEXT edges
//! to order chunks, independently of the engine ids or storage order.
mod comparison;
mod corrections;
mod text;
pub use comparison::Extraction;
pub use corrections::{Corrections, Merge, PendingCorrection, merge, rename, unlink};
pub use text::{Highlight, highlights};

use super::{
    DocumentShape, Runner,
    filter::{CompiledFilter, Filter, Output, compile},
};
use crate::{
    cypher::quote_name,
    result::{Node, Value, table::cell_text},
    session::{Params, Pending, RunOptions, Session, SessionError},
    settings::DocumentMapping,
    vectors,
};
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_CHUNKS: usize = 2_000;
const MAX_LINKS: usize = 20_000;

pub fn mapping(shape: &DocumentShape) -> DocumentMapping {
    DocumentMapping {
        document_label: shape.document.clone(),
        chunk_label: shape.chunk.clone(),
        chunk_to_document: shape.part_of.clone(),
        next_chunk: shape.next.clone(),
        chunk_to_entity: shape
            .mentions
            .as_ref()
            .map(|(_, kind)| kind.clone())
            .unwrap_or_default(),
    }
}

pub fn validate(m: &DocumentMapping) -> Result<(), String> {
    if [
        &m.document_label,
        &m.chunk_label,
        &m.chunk_to_document,
        &m.next_chunk,
    ]
    .iter()
    .any(|field| field.trim().is_empty())
    {
        return Err("Choose document and chunk labels and both relationship types.".into());
    }
    if m.chunk_label == m.document_label {
        return Err("Choose distinct labels for documents and chunks.".into());
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Entity {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub links: Vec<i64>,
    name_key: String,
}

#[derive(Debug, Clone)]
pub struct Relation {
    pub start: i64,
    pub kind: String,
    pub end: i64,
}

#[derive(Debug)]
pub struct Chunk {
    pub id: i64,
    pub text: String,
    /// Zero-based position in the complete NEXT chain, even when filtered.
    pub position: usize,
    pub entities: Vec<Entity>,
    pub relationships: Vec<Relation>,
    vector: Option<(String, Vec<f64>)>,
}

impl Chunk {
    pub fn similarity(&self, other: &Self) -> Option<f64> {
        let (property, left) = self.vector.as_ref()?;
        let (key, right) = other.vector.as_ref()?;
        if property != key {
            return None;
        }
        vectors::compare(left, right)?.similarity
    }

    pub fn name(&self, id: i64) -> Option<&str> {
        self.entities
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.name.as_str())
    }
}

#[derive(Debug)]
pub struct Document {
    pub key: Option<String>,
    pub title: String,
    pub chunks: Vec<Chunk>,
}
#[derive(Debug)]
pub struct Library {
    pub documents: Vec<Document>,
    pub shown: CompiledFilter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchBy {
    Position,
    Text,
}

#[derive(Clone)]
pub struct Anchor {
    key: Option<String>,
    title: String,
    position: usize,
    text: String,
}

impl Document {
    pub fn anchor(&self, chunk: &Chunk) -> Anchor {
        Anchor {
            key: self.key.clone(),
            title: self.title.clone(),
            position: chunk.position,
            text: chunk.text.clone(),
        }
    }
}

impl Anchor {
    /// A shared source id or title disambiguates positions across a corpus.
    /// An exact text match may also find a uniquely matching renamed source.
    pub fn locate<'a>(
        &self,
        library: &'a Library,
        by: MatchBy,
    ) -> Result<(&'a Document, &'a Chunk), &'static str> {
        let docs = &library.documents;
        let same = |doc: &Document| {
            self.key
                .as_ref()
                .is_some_and(|key| doc.key.as_ref() == Some(key))
        };
        let identified = docs.iter().any(same);
        let titled = docs.iter().any(|d| d.title == self.title);
        let mut matches = docs
            .iter()
            .filter(|d| {
                if identified {
                    same(d)
                } else if titled {
                    d.title == self.title
                } else {
                    by == MatchBy::Text
                }
            })
            .flat_map(|doc| doc.chunks.iter().map(move |chunk| (doc, chunk)))
            .filter(|(_, chunk)| match by {
                MatchBy::Position => chunk.position == self.position,
                MatchBy::Text => {
                    !self.text.trim().is_empty() && chunk.text.trim() == self.text.trim()
                }
            });
        let found = matches.next().ok_or("No matching chunk")?;
        if matches.next().is_some() {
            return Err("More than one match");
        }
        Ok(found)
    }
}

fn fail(message: impl Into<String>) -> SessionError {
    SessionError::Unsupported {
        message: message.into(),
    }
}

fn checked(
    rows: Vec<Vec<Value>>,
    limit: usize,
    what: &str,
) -> Result<Vec<Vec<Value>>, SessionError> {
    if rows.len() > limit {
        return Err(fail(format!(
            "Reader can load up to {limit} {what}. The full source exceeds that limit."
        )));
    }
    Ok(rows)
}

fn limit(n: usize) -> Params {
    Params::from([("limit".into(), Value::Integer(n as i64 + 1))])
}
fn id_list(ids: impl IntoIterator<Item = i64>) -> Value {
    Value::List(ids.into_iter().map(Value::Integer).collect())
}

fn field<'a>(node: &'a Node, keys: &[&'static str]) -> Option<(&'static str, &'a str)> {
    keys.iter().find_map(|&key| match node.properties.get(key) {
        Some(Value::String(name)) if !name.trim().is_empty() => Some((key, name.as_str())),
        _ => None,
    })
}

fn entity(node: &Node) -> Entity {
    let (key, name) = field(node, &["name", "title", "label", "id"]).unwrap_or(("name", ""));
    let kind = field(node, &["type", "kind"])
        .map(|(_, s)| s)
        .or_else(|| node.labels.first().map(String::as_str))
        .unwrap_or("Entity");
    Entity {
        id: node.id,
        name: name.to_owned(),
        kind: kind.to_owned(),
        name_key: key.to_owned(),
        links: vec![],
    }
}

fn chunk(node: Node) -> Chunk {
    let text = field(
        &node,
        &[
            "text",
            "body",
            "content",
            "chunkText",
            "chunk_text",
            "chunk",
        ],
    )
    .or_else(|| {
        node.properties
            .values()
            .filter_map(|v| match v {
                Value::String(s) if s.len() >= 32 => Some(("", s.as_str())),
                _ => None,
            })
            .max_by_key(|(_, s)| s.len())
    })
    .map(|(_, v)| v.to_owned())
    .unwrap_or_default();
    let vector = node
        .properties
        .iter()
        .filter_map(|(key, v)| {
            let coords = v.vector_coordinates()?;
            if coords.is_empty() || !coords.iter().all(|v| v.is_finite()) {
                return None;
            }
            Some((key.clone(), coords))
        })
        .min_by_key(|(key, _)| !matches!(key.as_str(), "embedding" | "vector"));
    let position = match node
        .properties
        .get("index")
        .or_else(|| node.properties.get("position"))
    {
        Some(Value::Integer(n)) => usize::try_from(*n).unwrap_or(usize::MAX),
        _ => usize::MAX,
    };
    Chunk {
        id: node.id,
        text,
        position,
        vector,
        entities: vec![],
        relationships: vec![],
    }
}

pub fn statement(mapping: &DocumentMapping) -> CompiledFilter {
    let mut params = limit(MAX_CHUNKS);
    for key in ["id", "name", "title"] {
        params.insert(key.into(), Value::String(key.into()));
    }
    CompiledFilter {
        statement: format!(
            "MATCH (c:{})-[:{}]->(d:{}) RETURN c, id(d), d[$id], d[$title], d[$name] LIMIT $limit",
            quote_name(&mapping.chunk_label),
            quote_name(&mapping.chunk_to_document),
            quote_name(&mapping.document_label)
        ),
        params,
        exclusive_date_end: None,
        second_step: None,
    }
}

/// A load is one cancellable read job. It returns no partial chains on an
/// error, over-limit result, cycle or branch.
pub fn load(
    session: &Session,
    mapping: DocumentMapping,
    filter: Option<Filter>,
    options: RunOptions,
) -> Pending<Library> {
    session.submit(move |engine, cancel| {
        validate(&mapping).map_err(fail)?;
        let options = RunOptions {
            safe_mode: None,
            ..options.as_background()
        };
        let mut runner = Runner::new(engine, &options, cancel);
        read(&mut runner, &mapping, filter.as_ref())
    })
}

fn read(
    runner: &mut Runner<'_>,
    m: &DocumentMapping,
    filter: Option<&Filter>,
) -> Result<Library, SessionError> {
    let mut shown = statement(m);
    let rows = runner.run(&shown.statement, shown.params.clone())?.rows;
    let mut sources = BTreeMap::new();
    let mut chunks = HashMap::new();
    let mut owner = HashMap::new();
    for row in checked(rows, MAX_CHUNKS, "chunks")? {
        let Ok([Value::Node(node), Value::Integer(doc), key, title, name]) =
            <[Value; 5]>::try_from(row)
        else {
            return Err(fail("Unexpected chunk row."));
        };
        let key = (!matches!(key, Value::Null)).then(|| cell_text(&key));
        let title = [title, name]
            .into_iter()
            .find_map(|v| match v {
                Value::String(t) => Some(t),
                _ => None,
            })
            .or_else(|| key.clone())
            .unwrap_or_else(|| format!("Document #{doc}"));
        sources.entry(doc).or_insert_with(|| Document {
            key,
            title,
            chunks: Vec::new(),
        });
        if owner.insert(node.id, doc).is_some_and(|old| old != doc) {
            return Err(fail(
                "A chunk belongs to more than one document. Check the mapping.",
            ));
        }
        chunks.insert(node.id, chunk(node));
    }
    if chunks.is_empty() {
        return Ok(Library {
            documents: vec![],
            shown,
        });
    }
    let mut params = limit(MAX_CHUNKS);
    let mut ids = chunks.keys().copied().collect::<Vec<_>>();
    ids.sort_unstable();
    params.insert("ids".into(), id_list(ids.iter().copied()));
    let chain = format!(
        "MATCH (c)-[:{}]->(n) WHERE id(c) IN $ids AND id(n) IN $ids RETURN id(c), id(n) LIMIT $limit",
        quote_name(&m.next_chunk)
    );
    let rows = runner.run(&chain, params.clone())?.rows;
    let mut next = HashMap::new();
    let mut incoming = HashSet::new();
    for row in checked(rows, MAX_CHUNKS, "chain links")? {
        let [Value::Integer(a), Value::Integer(b)] = row.as_slice() else {
            return Err(fail("Unexpected chain row."));
        };
        if owner.get(a) != owner.get(b) || next.insert(*a, *b).is_some() || !incoming.insert(*b) {
            return Err(fail(
                "The chunk chain crosses documents or branches. Check the mapping.",
            ));
        }
    }
    if !m.chunk_to_entity.is_empty() {
        params.insert("limit".into(), Value::Integer(MAX_LINKS as i64 + 1));
        fill_entities(runner, m, &mut chunks, params)?;
    }
    let visible = if let Some(filter) = filter.filter(|f| f.has_conditions()) {
        let ids = if filter.label == m.chunk_label {
            ids
        } else if filter.label == m.document_label {
            sources.keys().copied().collect()
        } else {
            return Err(fail(
                "Choose the chunk or document label to filter the reader.",
            ));
        };
        shown = compile(filter, &Output::Scatter { ids, colour: None })
            .map_err(|e| fail(e.to_string()))?;
        let rows = runner.filtered(&shown)?.rows;
        Some(
            rows.into_iter()
                .filter_map(|r| match r.first() {
                    Some(Value::Integer(id)) => Some(*id),
                    _ => None,
                })
                .collect::<HashSet<_>>(),
        )
    } else {
        None
    };
    let mut starts: Vec<_> = chunks
        .values()
        .filter(|c| !incoming.contains(&c.id))
        .map(|c| (c.position, c.id))
        .collect();
    starts.sort_unstable();
    let mut positions = HashMap::new();
    for (_, start) in starts {
        let mut current = Some(start);
        while let Some(id) = current {
            runner.check()?;
            let mut item = chunks
                .remove(&id)
                .ok_or_else(|| fail("No chunk at a chain endpoint."))?;
            let doc = owner[&id];
            let pos = positions.entry(doc).or_insert(0usize);
            item.position = *pos;
            *pos += 1;
            let key = if filter.is_some_and(|f| f.label == m.document_label) {
                doc
            } else {
                id
            };
            if visible.as_ref().is_none_or(|set| set.contains(&key)) {
                sources
                    .get_mut(&doc)
                    .expect("known source")
                    .chunks
                    .push(item);
            }
            current = next.get(&id).copied();
        }
    }
    if !chunks.is_empty() {
        return Err(fail("The chunk chain has a cycle. Check the mapping."));
    }
    let documents = sources
        .into_values()
        .filter(|doc| !doc.chunks.is_empty())
        .collect();
    Ok(Library { documents, shown })
}

fn fill_entities(
    runner: &mut Runner<'_>,
    m: &DocumentMapping,
    chunks: &mut HashMap<i64, Chunk>,
    mut params: Params,
) -> Result<(), SessionError> {
    let links = format!(
        "MATCH (e)-[r:{}]-(c) WHERE id(c) IN $ids RETURN e, id(r), id(c) LIMIT $limit",
        quote_name(&m.chunk_to_entity)
    );
    let rows = runner.run(&links, params.clone())?.rows;
    let mut entities = HashMap::<i64, Vec<i64>>::new();
    for row in checked(rows, MAX_LINKS, "entity links")? {
        let [Value::Node(node), Value::Integer(link), Value::Integer(id)] = row.as_slice() else {
            return Err(fail("Unexpected entity link."));
        };
        let Some(chunk) = chunks.get_mut(id) else {
            continue;
        };
        if let Some(found) = chunk.entities.iter_mut().find(|e| e.id == node.id) {
            found.links.push(*link);
        } else {
            let mut item = entity(node);
            item.links.push(*link);
            chunk.entities.push(item);
            entities.entry(node.id).or_default().push(*id);
        }
    }
    if entities.is_empty() {
        return Ok(());
    }
    params.insert("ids".into(), id_list(entities.keys().copied()));
    let edges = "MATCH (a)-[r]->(b) WHERE id(a) IN $ids AND id(b) IN $ids RETURN id(a),type(r),id(b) LIMIT $limit";
    let rows = runner.run(edges, params)?.rows;
    for row in checked(rows, MAX_LINKS, "relationships")? {
        runner.check()?;
        let [Value::Integer(a), Value::String(kind), Value::Integer(b)] = row.as_slice() else {
            return Err(fail("Unexpected entity relationship."));
        };
        for id in entities.get(a).into_iter().flatten() {
            if let Some(chunk) = chunks.get_mut(id).filter(|c| c.name(*b).is_some()) {
                chunk.relationships.push(Relation {
                    start: *a,
                    kind: kind.clone(),
                    end: *b,
                });
            }
        }
    }
    for c in chunks.values_mut() {
        c.entities.sort_by(|a, b| a.name.cmp(&b.name));
    }
    Ok(())
}
