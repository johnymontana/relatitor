//! Typed alignment and differences shared by desktop and browser catalogs.
use std::collections::BTreeMap;

pub(crate) fn put<K: Ord, V>(
    map: &mut BTreeMap<K, Vec<Option<V>>>,
    width: usize,
    column: usize,
    key: K,
    value: V,
) {
    map.entry(key)
        .or_insert_with(|| (0..width).map(|_| None).collect())[column] = Some(value);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Difference {
    Missing,
    Extra,
    Type,
    Count,
}

impl Difference {
    pub fn word(self) -> &'static str {
        match self {
            Self::Missing => "Missing",
            Self::Extra => "Extra",
            Self::Type => "Different type",
            Self::Count => "Different count",
        }
    }
}

pub(crate) fn compare<T: Eq>(
    a: Option<&T>,
    b: Option<&T>,
    known: impl Fn(&T) -> bool,
    count: impl Fn(&T) -> bool,
) -> Option<Difference> {
    match (a, b) {
        (None, None) => None,
        (Some(_), None) => Some(Difference::Missing),
        (None, Some(_)) => Some(Difference::Extra),
        (Some(a), Some(b)) if a == b || !known(a) || !known(b) => None,
        (Some(a), Some(b)) if count(a) && count(b) => Some(Difference::Count),
        _ => Some(Difference::Type),
    }
}
