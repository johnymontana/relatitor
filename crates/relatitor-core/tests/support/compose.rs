//! Plans for graph composition over fresh stores.

use std::collections::BTreeSet;
use std::path::Path;

use relatitor_core::fleet::compose::{Plan, Source};
use relatitor_core::fleet::{Registry, Row, Sources};

/// The Fleet row of the store at `path`, as a scan of recents finds it.
pub fn row(path: &Path) -> Row {
    Registry::default()
        .scan(&Sources {
            recents: vec![path.to_owned()],
            ..Default::default()
        })
        .rows
        .pop()
        .expect("a Fleet row")
}

/// Every label of each store, with no quorum and no accepted matches.
pub fn plan(paths: &[&Path]) -> Plan {
    Plan {
        sources: paths
            .iter()
            .map(|p| Source {
                row: row(p),
                labels: BTreeSet::new(),
            })
            .collect(),
        ..Default::default()
    }
}
