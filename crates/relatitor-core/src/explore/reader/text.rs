//! Unicode lowercase matching, while highlights use byte offsets in the
//! unmodified source. Longest name wins when highlights overlap.
use super::Chunk;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Highlight {
    pub bytes: Range<usize>,
    pub entity: i64,
}

pub fn highlights(chunk: &Chunk) -> (Vec<Highlight>, Vec<i64>) {
    let mut lower = String::new();
    let mut original = Vec::new();
    for (i, ch) in chunk.text.char_indices() {
        lower.extend(ch.to_lowercase());
        original.resize(lower.len(), i);
    }
    original.push(chunk.text.len());
    let mut matches = vec![];
    let mut unmatched = vec![];
    for e in &chunk.entities {
        let name = e.name.trim().to_lowercase();
        let before = matches.len();
        if !name.is_empty() {
            for (start, _) in lower.match_indices(&name) {
                let bytes = original[start]..original[start + name.len()];
                if !bytes.is_empty() {
                    matches.push(Highlight {
                        bytes,
                        entity: e.id,
                    });
                }
            }
        }
        if matches.len() == before {
            unmatched.push(e.id);
        }
    }
    matches.sort_by_key(|h| (h.bytes.start, std::cmp::Reverse(h.bytes.end)));
    let mut end = 0;
    matches.retain(|h| {
        if h.bytes.start < end {
            return false;
        }
        end = h.bytes.end;
        true
    });
    (matches, unmatched)
}

#[cfg(test)]
mod tests {
    use super::super::Entity;
    use super::*;
    #[test]
    fn original_utf8_offsets_and_overlapping_names() {
        let entities = ["Río", "Río Alto", "ghost"]
            .iter()
            .enumerate()
            .map(|(id, name)| Entity {
                id: id as i64,
                name: name.to_string(),
                kind: "Place".into(),
                links: vec![],
                name_key: "name".into(),
            })
            .collect();
        let c = Chunk {
            id: 9,
            text: "Łódź ▸ RÍO ALTO, río.".into(),
            entities,
            vector: None,
            position: 0,
            relationships: vec![],
        };
        let (found, missing) = highlights(&c);
        assert_eq!(missing, [2]);
        assert_eq!(
            found
                .iter()
                .map(|h| &c.text[h.bytes.clone()])
                .collect::<Vec<_>>(),
            ["RÍO ALTO", "río"]
        );
    }
}
