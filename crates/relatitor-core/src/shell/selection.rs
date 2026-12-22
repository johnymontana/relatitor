//! What is selected, for the inspector: one element, several, or none
//! (issue #31).
//!
//! [`SelectedElements`] is an ordered list of [`Selected`] with no repeats. The
//! inspector shows the element itself when there is one, and a count and a
//! list when there are several. The graph page reports a selection by node
//! and relationship ids; [`selected_from_page`] turns it into elements by the
//! tab the page shows: on the Query graph a node is a node, on the Overview's
//! schema graph a node stands for a label and a relationship for a type.

use super::route::{DatabaseTab, Selected};
use crate::graph::{GraphModel, Selection as GraphSelection};

/// What the inspector shows: the selected elements, in the order they were
/// selected, each once. The default is nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct SelectedElements {
    items: Vec<Selected>,
}

impl SelectedElements {
    /// Nothing selected.
    pub fn none() -> Self {
        Self::default()
    }

    /// One element.
    pub fn one(selected: Selected) -> Self {
        Self {
            items: vec![selected],
        }
    }

    /// The elements of `items`, in order, each kept once.
    pub fn from_items(items: impl IntoIterator<Item = Selected>) -> Self {
        // A bulk table selection can include thousands of rows with
        // repeated endpoints. Keep first appearance in linear time.
        let mut seen = std::collections::HashSet::new();
        Self {
            items: items
                .into_iter()
                .filter(|item| seen.insert(item.clone()))
                .collect(),
        }
    }

    /// Every node of a graph selection, then every relationship, in the
    /// selection's order.
    pub fn from_graph(selection: &GraphSelection) -> Self {
        Self::from_items(
            selection
                .nodes
                .iter()
                .map(|id| Selected::Node(id.as_str().into()))
                .chain(
                    selection
                        .relationships
                        .iter()
                        .map(|id| Selected::Relationship(id.as_str().into())),
                ),
        )
    }

    /// Adds `selected` at the end, unless it is there already.
    pub fn push(&mut self, selected: Selected) {
        if !self.items.contains(&selected) {
            self.items.push(selected);
        }
    }

    /// The first element: what the inspector shows when there is one.
    pub fn first(&self) -> Option<&Selected> {
        self.items.first()
    }

    pub fn items(&self) -> &[Selected] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Whether more than one element is selected: the inspector shows a count
    /// and a list.
    pub fn is_many(&self) -> bool {
        self.items.len() > 1
    }

    pub fn contains(&self, selected: &Selected) -> bool {
        self.items.contains(selected)
    }

    /// The elements `model` still shows, in the same order (issue #320): a
    /// node or a relationship whose id it holds, a label that one of its
    /// nodes carries, and a type that one of its relationships has. A new
    /// result keeps only these selected, so the inspector never shows an
    /// element that is no longer on screen. The label and type tests are
    /// those of the legend (`result_view::label_selection`).
    pub fn kept_in(&self, model: &GraphModel) -> SelectedElements {
        let shown = |selected: &&Selected| match selected {
            Selected::Node(id) => model.node(id).is_some(),
            Selected::Relationship(id) => model.relationship(id).is_some(),
            Selected::Label(label) => model
                .nodes()
                .iter()
                .any(|n| n.labels.iter().any(|l| l == label)),
            Selected::RelationshipType(rel_type) => model
                .relationships()
                .iter()
                .any(|r| &r.rel_type == rel_type),
        };
        Self {
            items: self.items.iter().filter(shown).cloned().collect(),
        }
    }
}

impl From<Option<Selected>> for SelectedElements {
    fn from(selected: Option<Selected>) -> Self {
        selected.map_or_else(Self::none, Self::one)
    }
}

/// The elements a selection on the graph page of `tab` stands for. On the
/// Query graph, and any other, the nodes and relationships themselves
/// ([`SelectedElements::from_graph`]). On the Overview's schema graph a node
/// is a label, named by its first label, and a relationship is a relationship
/// type; two that name the same label or type count once. Ids `model` does not
/// hold are left out there.
pub fn selected_from_page(
    tab: DatabaseTab,
    selection: &GraphSelection,
    model: &GraphModel,
) -> SelectedElements {
    match tab {
        DatabaseTab::Overview => {
            let labels = selection.nodes.iter().filter_map(|id| {
                let label = model.node(id)?.labels.first()?;
                Some(Selected::Label(label.clone()))
            });
            let types = selection.relationships.iter().filter_map(|id| {
                let rel = model.relationship(id)?;
                Some(Selected::RelationshipType(rel.rel_type.clone()))
            });
            SelectedElements::from_items(labels.chain(types))
        }
        _ => SelectedElements::from_graph(selection),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DEFAULT_NODE_SIZE, GraphNode, GraphRelationship};
    use crate::shell::{DatabaseRef, Route};

    fn node(id: &str) -> Selected {
        Selected::Node(id.into())
    }

    fn schema_graph() -> GraphModel {
        let label = |id: &str, name: &str| GraphNode {
            id: id.into(),
            labels: vec![name.into()],
            caption: name.into(),
            slot: 0,
            size: DEFAULT_NODE_SIZE,
            amount: None,
            pinned: None,
        };
        let rel = |id: &str, from: &str, to: &str, rel_type: &str| GraphRelationship {
            id: id.into(),
            from: from.into(),
            to: to.into(),
            rel_type: rel_type.into(),
            caption: rel_type.into(),
            width: 1.,
        };
        let mut model = GraphModel::new();
        model
            .add(
                vec![label("p", "Person"), label("c", "Company")],
                vec![
                    rel("w1", "p", "c", "WORKS_AT"),
                    rel("k1", "p", "p", "KNOWS"),
                    rel("w2", "p", "c", "WORKS_AT"),
                ],
            )
            .unwrap();
        model
    }

    #[test]
    fn elements_keep_their_order_and_each_once() {
        let none = SelectedElements::none();
        assert!(none.is_empty() && !none.is_many());
        assert_eq!(none.first(), None);
        assert_eq!(SelectedElements::default(), none);

        let one = SelectedElements::one(node("1"));
        assert_eq!(one.len(), 1);
        assert!(!one.is_many());
        assert_eq!(one.first(), Some(&node("1")));

        let many = SelectedElements::from_items([node("2"), node("1"), node("2")]);
        assert_eq!(many.items(), [node("2"), node("1")]);
        assert!(many.is_many());
        assert!(many.contains(&node("1")));
        assert!(!many.contains(&node("3")));

        assert_eq!(SelectedElements::from(None), none);
        assert_eq!(SelectedElements::from(Some(node("1"))), one);
    }

    #[test]
    fn a_graph_selection_is_its_nodes_then_its_relationships() {
        let selection = GraphSelection {
            nodes: vec!["n2".into(), "n1".into()],
            relationships: vec!["r9".into()],
        };
        let elements = SelectedElements::from_graph(&selection);
        assert_eq!(
            elements.items(),
            [node("n2"), node("n1"), Selected::Relationship("r9".into())]
        );
        // The first element is what the single-element selection always was.
        assert_eq!(elements.first().cloned(), Selected::from_graph(&selection));
    }

    #[test]
    fn on_query_the_page_selects_nodes_and_relationships() {
        let selection = GraphSelection {
            nodes: vec!["p".into()],
            relationships: vec!["w1".into()],
        };
        let elements = selected_from_page(DatabaseTab::Query, &selection, &schema_graph());
        assert_eq!(elements, SelectedElements::from_graph(&selection));
    }

    #[test]
    fn on_overview_a_node_is_a_label_and_a_relationship_a_type() {
        let model = schema_graph();
        let selection = GraphSelection {
            nodes: vec!["c".into(), "p".into(), "gone".into()],
            relationships: vec!["w1".into(), "w2".into(), "k1".into()],
        };
        let elements = selected_from_page(DatabaseTab::Overview, &selection, &model);
        assert_eq!(
            elements.items(),
            [
                Selected::Label("Company".into()),
                Selected::Label("Person".into()),
                Selected::RelationshipType("WORKS_AT".into()),
                Selected::RelationshipType("KNOWS".into()),
            ]
        );
        let one = GraphSelection {
            nodes: vec!["p".into()],
            relationships: Vec::new(),
        };
        assert_eq!(
            selected_from_page(DatabaseTab::Overview, &one, &model),
            SelectedElements::one(Selected::Label("Person".into()))
        );
        assert!(
            selected_from_page(DatabaseTab::Overview, &GraphSelection::default(), &model)
                .is_empty()
        );
    }

    #[test]
    fn the_graph_follows_every_element_the_inspector_lists() {
        use crate::graph::result_view::{mirror, mirror_all, selection_for_all};
        let mut model = schema_graph();
        let nothing = SelectedElements::none();
        assert_eq!(mirror_all(&nothing, &model), None);

        // A box of two nodes drawn on the page: in step, all of it kept.
        let page = GraphSelection {
            nodes: vec!["p".into(), "c".into()],
            relationships: Vec::new(),
        };
        model.record_selection(page.clone());
        let boxed = SelectedElements::from_graph(&page);
        assert_eq!(mirror_all(&boxed, &model), None);
        // The single-element mirror still sees the box as in step.
        assert_eq!(mirror(boxed.first(), &model), None);

        // Narrowed to one from the inspector's list: the graph follows.
        let narrowed = SelectedElements::one(node("c"));
        assert_eq!(
            mirror_all(&narrowed, &model),
            Some(GraphSelection::of_nodes(["c"]))
        );

        // A label and a type together: the union, each id once.
        let mixed = SelectedElements::from_items([
            Selected::Label("Person".into()),
            node("p"),
            Selected::RelationshipType("WORKS_AT".into()),
            Selected::Relationship("w1".into()),
            node("missing"),
        ]);
        let want = selection_for_all(&mixed, &model);
        assert_eq!(want.nodes, ["p"]);
        assert_eq!(want.relationships, ["w1", "w2"]);
        model.select(want.clone());
        assert_eq!(mirror_all(&mixed, &model), None);

        // Cleared: the graph clears.
        assert_eq!(
            mirror_all(&nothing, &model),
            Some(GraphSelection::default())
        );
    }

    fn rel(id: &str) -> Selected {
        Selected::Relationship(id.into())
    }

    #[test]
    fn kept_when_the_node_is_in_the_new_graph() {
        let selected = SelectedElements::one(node("p"));
        assert_eq!(selected.kept_in(&schema_graph()), selected);
    }

    #[test]
    fn cleared_when_the_node_is_not() {
        let selected = SelectedElements::one(node("gone"));
        assert!(selected.kept_in(&schema_graph()).is_empty());
    }

    #[test]
    fn a_relationship_is_kept_or_cleared_by_id() {
        let model = schema_graph();
        let kept = SelectedElements::one(rel("w2"));
        assert_eq!(kept.kept_in(&model), kept);
        assert!(SelectedElements::one(rel("w9")).kept_in(&model).is_empty());
        // A node id is not a relationship id.
        assert!(SelectedElements::one(rel("p")).kept_in(&model).is_empty());
    }

    #[test]
    fn several_selected_keep_those_present_in_order() {
        let selected =
            SelectedElements::from_items([node("x"), rel("k1"), node("c"), rel("r0"), node("p")]);
        assert_eq!(
            selected.kept_in(&schema_graph()).items(),
            [rel("k1"), node("c"), node("p")]
        );
    }

    #[test]
    fn a_label_is_kept_while_a_node_carries_it() {
        let model = schema_graph();
        let person = SelectedElements::one(Selected::Label("Person".into()));
        assert_eq!(person.kept_in(&model), person);
        let city = SelectedElements::one(Selected::Label("City".into()));
        assert!(city.kept_in(&model).is_empty());
    }

    #[test]
    fn a_type_is_kept_while_a_relationship_has_it() {
        let model = schema_graph();
        let knows = SelectedElements::one(Selected::RelationshipType("KNOWS".into()));
        assert_eq!(knows.kept_in(&model), knows);
        let likes = SelectedElements::one(Selected::RelationshipType("LIKES".into()));
        assert!(likes.kept_in(&model).is_empty());
    }

    #[test]
    fn an_empty_graph_keeps_nothing() {
        let selected = SelectedElements::from_items([
            node("p"),
            rel("w1"),
            Selected::Label("Person".into()),
            Selected::RelationshipType("KNOWS".into()),
        ]);
        assert!(selected.kept_in(&GraphModel::new()).is_empty());
        assert!(SelectedElements::none().kept_in(&schema_graph()).is_empty());
    }

    #[test]
    fn the_route_holds_many_and_keeps_the_single_element_accessors() {
        let mut route = Route::new();
        // No database open: the idle view holds the selection.
        route.select_many(SelectedElements::from_items([node("a"), node("b")]));
        assert_eq!(route.selected_elements().len(), 2);
        assert_eq!(route.selection(), Some(&node("a")));
        route.select(None);
        assert!(route.selected_elements().is_empty());
        assert_eq!(route.selection(), None);

        route
            .workspace_mut()
            .begin_open(DatabaseRef::from_path("/a"));
        assert!(route.selected_elements().is_empty());
        route.select(Some(node("1")));
        assert_eq!(route.selected_elements(), &SelectedElements::one(node("1")));
        route.select_many(SelectedElements::from_items([node("2"), node("3")]));
        assert_eq!(route.selection(), Some(&node("2")));
        assert!(route.selected_elements().is_many());
        let db = route.workspace().active().unwrap();
        assert_eq!(db.selected_elements().items(), [node("2"), node("3")]);
        assert_eq!(db.selection(), Some(&node("2")));

        // A second database keeps its own.
        route
            .workspace_mut()
            .begin_open(DatabaseRef::from_path("/b"));
        assert!(route.selected_elements().is_empty());
        route.select(Some(Selected::Label("Person".into())));
        let a = route.workspace().find(std::path::Path::new("/a")).unwrap();
        assert!(route.workspace_mut().activate(a));
        assert_eq!(route.selected_elements().len(), 2);
    }
}
