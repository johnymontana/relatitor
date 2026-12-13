//! The statements the inspector runs. Each is a constant; the element id, the
//! relationship type, the direction, the page and the limits are parameters,
//! never written into the text. Every read is bounded by a `LIMIT`, so each runs
//! under safe mode: Relate 1.6.0 refuses an unbounded `MATCH … RETURN`, and a
//! grouped `count(*)` without a `LIMIT` too.

/// A node by its id.
pub const NODE_BY_ID: &str = "MATCH (n) WHERE id(n) = $id RETURN n LIMIT 1";

/// A relationship by its id, with its start and end nodes.
pub const RELATIONSHIP_BY_ID: &str = "MATCH (a)-[r]->(b) WHERE id(r) = $id RETURN r, a, b LIMIT 1";

/// A node's relationships counted by type and direction: `outgoing` is true
/// when the node is the start. A self-loop is outgoing. At most `$groups`
/// groups.
pub const NEIGHBOUR_GROUPS: &str = "MATCH (n)-[r]-() WHERE id(n) = $id \
     WITH DISTINCT n, r \
     RETURN type(r) AS type, startNode(r) = n AS outgoing, count(*) AS count \
     ORDER BY type, outgoing DESC LIMIT $groups";

/// One page of a node's relationships of one type and direction, with the
/// node at the other end, in id order.
pub const NEIGHBOURS: &str = "MATCH (n)-[r]-(m) WHERE id(n) = $id \
     AND type(r) = $type AND (startNode(r) = n) = $outgoing \
     WITH DISTINCT r, m \
     RETURN r, m ORDER BY id(r) SKIP $skip LIMIT $limit";

/// An expansion (issue #33): a node's relationships of every type, either
/// way, with the node at the other end, in id order, at most `$limit`.
pub const EXPAND_ALL: &str = "MATCH (n)-[r]-(m) WHERE id(n) = $id \
     WITH DISTINCT r, m \
     RETURN r, m ORDER BY id(r) LIMIT $limit";

/// An expansion in one direction: `outgoing` is true for the relationships
/// the node starts. A self-loop is outgoing.
pub const EXPAND_DIRECTION: &str = "MATCH (n)-[r]-(m) WHERE id(n) = $id \
     AND (startNode(r) = n) = $outgoing \
     WITH DISTINCT r, m \
     RETURN r, m ORDER BY id(r) LIMIT $limit";

/// An expansion of one relationship type, either way.
pub const EXPAND_TYPE: &str = "MATCH (n)-[r]-(m) WHERE id(n) = $id \
     AND type(r) = $type \
     WITH DISTINCT r, m \
     RETURN r, m ORDER BY id(r) LIMIT $limit";

/// A node matched by its id, the id a parameter ([`super::match_statement`]).
/// Copy Cypher's text is formatted from the integer id instead
/// ([`super::cypher_to_copy`]).
pub const MATCH_NODE: &str = "MATCH (n) WHERE id(n) = $id RETURN n";

/// A relationship matched by its id, the id a parameter.
pub const MATCH_RELATIONSHIP: &str = "MATCH ()-[r]->() WHERE id(r) = $id RETURN r";

/// The node Open in Query loads into the Query tab (issue #243), the id the
/// `$id` parameter in the Params panel ([`super::query_to_open`]). `LIMIT 1`
/// lets it run under safe mode, as Copy Cypher's text does.
pub const OPEN_NODE: &str = "MATCH (n) WHERE id(n) = $id RETURN n LIMIT 1";

/// The relationship Open in Query loads, the id the `$id` parameter.
pub const OPEN_RELATIONSHIP: &str = "MATCH ()-[r]->() WHERE id(r) = $id RETURN r LIMIT 1";
