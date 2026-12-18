//! Compare extraction records independently of whether their names occur
//! in the source. Node and relationship ids are local to each store.
use super::{Chunk, Entity, highlights};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
struct Name<'a> {
    name: &'a str,
    kind: &'a str,
}

impl<'a> From<&'a Entity> for Name<'a> {
    fn from(entity: &'a Entity) -> Self {
        Self {
            name: &entity.name,
            kind: &entity.kind,
        }
    }
}

impl std::fmt::Display for Name<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = if self.name.is_empty() {
            "Unnamed"
        } else {
            self.name
        };
        write!(f, "{name} ({})", self.kind)
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum Record<'a> {
    Entity(Name<'a>),
    Relationship(Name<'a>, &'a str, Name<'a>),
}

impl std::fmt::Display for Record<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Entity(name) => write!(f, "{name}"),
            Self::Relationship(a, kind, b) => write!(f, "{a} — {kind} → {b}"),
        }
    }
}

/// Counts refer to linked entities once each, even when names repeat
/// or a longer overlapping name wins a highlight.
#[derive(Debug, PartialEq, Eq)]
pub struct Extraction {
    pub position: usize,
    pub mentions: usize,
    pub located: Vec<String>,
    pub unlocated: Vec<String>,
    pub relationships: Vec<String>,
    pub changes: Vec<String>,
}

impl Chunk {
    fn records(&self) -> impl Iterator<Item = (Record<'_>, Option<i64>)> {
        let names: HashMap<_, _> = self
            .entities
            .iter()
            .map(|e| (e.id, Name::from(e)))
            .collect();
        let entities = self
            .entities
            .iter()
            .map(|e| (Record::Entity(e.into()), Some(e.id)));
        let relationships = self.relationships.iter().map(move |r| {
            (
                Record::Relationship(names[&r.start], &r.kind, names[&r.end]),
                None,
            )
        });
        entities.chain(relationships)
    }

    /// Use the same accounting for a reference chunk and every matched
    /// chunk. Repeated records contribute their full multiplicity.
    pub fn extraction(&self, reference: Option<&Chunk>) -> Extraction {
        let (highlights, missing) = highlights(self);
        let missing: HashSet<_> = missing.into_iter().collect();
        let mut out = Extraction {
            position: self.position,
            mentions: highlights.len(),
            located: vec![],
            unlocated: vec![],
            relationships: vec![],
            changes: vec![],
        };
        let mut changes = BTreeMap::new();
        if let Some(reference) = reference {
            for (record, _) in reference.records() {
                *changes.entry(record).or_insert(0isize) -= 1;
            }
        }
        for (record, id) in self.records() {
            let group = match id {
                Some(id) if missing.contains(&id) => &mut out.unlocated,
                Some(_) => &mut out.located,
                None => &mut out.relationships,
            };
            group.push(record.to_string());
            if reference.is_some() {
                *changes.entry(record).or_insert(0) += 1;
            }
        }
        for (record, delta) in changes {
            let verb = if delta > 0 { "Added" } else { "Removed" };
            for _ in 0..delta.unsigned_abs() {
                out.changes.push(format!("{verb} · {record}"));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::explore::{
        filter::CompiledFilter,
        reader::{Document, Library, MatchBy, Relation},
    };

    fn sample(text: &str, position: usize, names: &[&str]) -> Chunk {
        Chunk {
            id: position as i64,
            position,
            text: text.into(),
            entities: names
                .iter()
                .enumerate()
                .map(|(id, name)| Entity {
                    id: id as i64,
                    name: name.to_string(),
                    kind: "Place".into(),
                    links: vec![],
                    name_key: "name".into(),
                })
                .collect(),
            relationships: vec![],
            vector: None,
        }
    }

    #[test]
    fn repeated_mentions_and_missing_text_do_not_change_the_extraction() {
        let reference = sample("The river and the RIVER", 1, &["river", "mill"]);
        let summary = reference.extraction(None);
        assert_eq!(summary.mentions, 2);
        assert_eq!(summary.located, ["river (Place)"]);
        assert_eq!(summary.unlocated, ["mill (Place)"]);
        let copy = sample("The mill", 1, &["mill", "river"]);
        let found = copy.extraction(Some(&reference));
        assert_eq!(found.located, summary.unlocated);
        assert_eq!(found.unlocated, summary.located);
        assert!(found.changes.is_empty());
    }

    #[test]
    fn changes_use_names_types_multiplicity_and_directed_endpoints() {
        let mut reference = sample("The river", 1, &["river", "mill", "mill", "bridge"]);
        let mut copy = sample("The river", 1, &["mill", "river", "gauge"]);
        let edge = Relation {
            start: 0,
            kind: "NEAR".into(),
            end: 1,
        };
        reference.relationships.push(edge.clone());
        copy.relationships.push(edge);
        let found = copy.extraction(Some(&reference));
        assert_eq!(found.relationships, ["mill (Place) — NEAR → river (Place)"]);
        assert_eq!(
            found.changes,
            [
                "Removed · bridge (Place)",
                "Added · gauge (Place)",
                "Removed · mill (Place)",
                "Added · mill (Place) — NEAR → river (Place)",
                "Removed · river (Place) — NEAR → mill (Place)",
            ]
        );
    }

    #[test]
    fn ambiguous_absent_and_unrelated_chunks_are_not_differences() {
        let doc = Document {
            key: None,
            title: "Survey".into(),
            chunks: vec![sample("Gauge", 1, &[])],
        };
        let anchor = doc.anchor(&doc.chunks[0]);
        let mut library = Library {
            documents: vec![Document {
                key: None,
                title: doc.title.clone(),
                chunks: vec![sample("Gauge", 0, &[]), sample(" Gauge ", 1, &[])],
            }],
            shown: CompiledFilter {
                statement: String::new(),
                params: Default::default(),
                exclusive_date_end: None,
                second_step: None,
            },
        };
        assert_eq!(
            anchor.locate(&library, MatchBy::Text).unwrap_err(),
            "More than one match"
        );
        assert_eq!(
            anchor
                .locate(&library, MatchBy::Position)
                .unwrap()
                .1
                .position,
            1
        );
        library.documents[0].chunks.pop();
        assert_eq!(
            anchor.locate(&library, MatchBy::Position).unwrap_err(),
            "No matching chunk"
        );
        library.documents[0].title = "Different source".into();
        library.documents[0].chunks[0].position = 1;
        assert_eq!(
            anchor.locate(&library, MatchBy::Position).unwrap_err(),
            "No matching chunk"
        );
        assert!(anchor.locate(&library, MatchBy::Text).is_ok());
        library.documents[0].chunks[0].text = "Unrelated".into();
        assert_eq!(
            anchor.locate(&library, MatchBy::Text).unwrap_err(),
            "No matching chunk"
        );
    }
}
