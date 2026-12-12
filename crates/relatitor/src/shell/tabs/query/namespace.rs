//! The namespaces the namespace pill offers (issue #35 fills the list from
//! the store). App sessions open with the ontology preview on (ADR-0035), so
//! the ontologies namespace is always there.

use relatitor_core::session::Namespace;
use relatitor_core::shell::OpenDatabase;

pub fn choices(db: &OpenDatabase) -> Vec<Namespace> {
    let _ = db;
    vec![Namespace::Data, Namespace::System, Namespace::Ontologies]
}
