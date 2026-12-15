//! Directed schema paths for Map lines and related dates.

use crate::catalog::SchemaPattern;
use crate::cypher::quote_name;

/// One relationship of a candidate path: its type, whether it is followed
/// from its start to its end (`forward`) or the other way, and the label it
/// leads to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathStep {
    pub rel_type: String,
    pub forward: bool,
    pub to: String,
}

impl PathStep {
    /// The directed step as written in both path pickers.
    pub(super) fn words(&self) -> String {
        if self.forward {
            format!(" -{}-> {}", self.rel_type, self.to)
        } else {
            format!(" <-{}- {}", self.rel_type, self.to)
        }
    }

    /// The directions in which a schema pattern can be followed from a label.
    pub(crate) fn from_pattern(pattern: &SchemaPattern, from: &str) -> impl Iterator<Item = Self> {
        [
            (pattern.from == from).then(|| Self {
                rel_type: pattern.rel_type.clone(),
                forward: true,
                to: pattern.to.clone(),
            }),
            (pattern.to == from).then(|| Self {
                rel_type: pattern.rel_type.clone(),
                forward: false,
                to: pattern.from.clone(),
            }),
        ]
        .into_iter()
        .flatten()
    }

    /// A quoted relationship and its destination. The caller supplies a
    /// variable name from the statement, never a value from the store.
    pub(super) fn pattern_end(&self, name: &str) -> Option<String> {
        if self.to.is_empty() || self.rel_type.is_empty() {
            return None;
        }
        let rel = quote_name(&self.rel_type);
        let label = quote_name(&self.to);
        Some(if self.forward {
            format!("-[:{rel}]->({name}:{label})")
        } else {
            format!("<-[:{rel}]-({name}:{label})")
        })
    }
}
