//! Routing: which scope, database, tab and selection the window shows, held in
//! one place.
//!
//! The shell has three scopes (`docs/architecture.md`, "Scopes"): the fleet, one
//! database and one element. The element scope is the inspector, so it is a
//! selection inside the database scope rather than a scope of its own. Settings is
//! a page of its own, reached from the bottom of the rail.

use std::path::{Path, PathBuf};

use super::layout::ShellLayout;
use super::selection::SelectedElements;
use super::workspace::{OpenDatabase, Workspace};
use crate::edit::ElementId;
use crate::edit::canvas::parse_id;
use crate::graph::Selection as GraphSelection;

/// What fills the window beside the rail.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Every database on this device: fleet home.
    Fleet,
    /// One database, with its tabs.
    #[default]
    Database,
    /// The app's settings.
    Settings,
}

/// A milestone of the build plan, named where a placeholder says what is coming.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Milestone {
    /// Its short id, such as `M1`.
    pub id: &'static str,
    /// Its title, such as `One database, read-only`.
    pub title: &'static str,
}

impl Milestone {
    pub const M1: Milestone = Milestone {
        id: "M1",
        title: "One database, read-only",
    };
    pub const M2: Milestone = Milestone {
        id: "M2",
        title: "Lenses and operate",
    };
    pub const M3: Milestone = Milestone {
        id: "M3",
        title: "Ask and ontology",
    };
    pub const M5: Milestone = Milestone {
        id: "M5",
        title: "Fleet",
    };

    /// `M1 · One database, read-only`.
    pub fn label(self) -> String {
        format!("{} · {}", self.id, self.title)
    }
}

/// The primary tabs of a database, in the order they are drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DatabaseTab {
    #[default]
    Overview,
    Query,
    Ask,
    Explore,
    Ontology,
    Schema,
    Operate,
}

impl DatabaseTab {
    /// Every tab, in order.
    pub const ALL: [DatabaseTab; 7] = [
        DatabaseTab::Overview,
        DatabaseTab::Query,
        DatabaseTab::Ask,
        DatabaseTab::Explore,
        DatabaseTab::Ontology,
        DatabaseTab::Schema,
        DatabaseTab::Operate,
    ];

    /// The tab's label.
    pub fn title(self) -> &'static str {
        match self {
            DatabaseTab::Overview => "Overview",
            DatabaseTab::Query => "Query",
            DatabaseTab::Ask => "Ask",
            DatabaseTab::Explore => "Explore",
            DatabaseTab::Ontology => "Ontology",
            DatabaseTab::Schema => "Schema",
            DatabaseTab::Operate => "Operate",
        }
    }

    /// What the tab is for, in one sentence (`docs/design/screens.md`).
    pub fn summary(self) -> &'static str {
        match self {
            DatabaseTab::Overview => {
                "Headline counts, the schema graph, the catalog and findings, with no query typed."
            }
            DatabaseTab::Query => {
                "Write Cypher and see the result as a graph, a table, a plan or raw JSON."
            }
            DatabaseTab::Ask => {
                "Ask a question in words; the answer comes back as Cypher you can check and run."
            }
            DatabaseTab::Explore => {
                "Lenses over the data: graph, table, map, time, vectors and reader."
            }
            DatabaseTab::Ontology => "Edit the ontology as a graph and as a document, in step.",
            DatabaseTab::Schema => "Property profiles for every label and relationship type.",
            DatabaseTab::Operate => "Serve, back up and convert this database.",
        }
    }

    /// The milestone in which the tab's content arrives.
    pub fn milestone(self) -> Milestone {
        match self {
            DatabaseTab::Overview | DatabaseTab::Query | DatabaseTab::Schema => Milestone::M1,
            DatabaseTab::Explore | DatabaseTab::Operate => Milestone::M2,
            DatabaseTab::Ask | DatabaseTab::Ontology => Milestone::M3,
        }
    }

    /// Whether the tab draws a graph on its database's graph surface: the Query
    /// and Ask results, Overview schema, Ontology and Explore Graph lens (ADR-0047).
    /// The Explore tab draws it only while its Graph lens shows
    /// (`OpenDatabase::draws_graph`).
    pub fn shows_graph(self) -> bool {
        matches!(
            self,
            DatabaseTab::Overview
                | DatabaseTab::Query
                | DatabaseTab::Ask
                | DatabaseTab::Explore
                | DatabaseTab::Ontology
        )
    }

    /// The tab's position, from 0.
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|tab| *tab == self)
            .expect("every tab is in ALL")
    }

    /// The tab at `index`, if there is one.
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// The tab after this one, wrapping round to the first.
    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    /// The tab before this one, wrapping round to the last.
    pub fn previous(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// Whether the open database can change (ADR-0006). The mode pill always shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Opened read-only at a point in time. The default.
    #[default]
    ReadOnlySnapshot,
    /// Read-only, following another process's commits as they land.
    ReadOnlyLive,
    /// Read-only through a local HTTP endpoint.
    Remote,
    /// Edit mode: Relatitor holds the writer lease.
    Editing,
}

impl Mode {
    pub const ALL: [Mode; 4] = [
        Mode::ReadOnlySnapshot,
        Mode::ReadOnlyLive,
        Mode::Remote,
        Mode::Editing,
    ];

    /// The words on the mode pill.
    pub fn label(self) -> &'static str {
        match self {
            Mode::ReadOnlySnapshot => "Read-only · snapshot",
            Mode::ReadOnlyLive => "Read-only · live",
            Mode::Remote => "Remote · read-only",
            Mode::Editing => "Editing",
        }
    }

    pub fn is_read_only(self) -> bool {
        self != Mode::Editing
    }
}

/// A store the shell can open: its name and where it is. Opening one from a
/// dialog, a drop or the recents is issue #17.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DatabaseRef {
    /// The name in the breadcrumb: the store's file or folder name.
    pub name: String,
    /// Where the store is.
    pub path: PathBuf,
    /// The path identifies the locked entry. It cannot establish which
    /// store the server actually exposes.
    served_port: Option<std::num::NonZeroU16>,
}

impl DatabaseRef {
    /// A database named after the last part of `path`.
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        Self {
            name,
            path,
            served_port: None,
        }
    }

    pub fn through_http(mut self, port: std::num::NonZeroU16) -> Self {
        self.served_port = Some(port);
        self.name = format!("{} · 127.0.0.1:{port}", self.name);
        self
    }

    pub fn served_port(&self) -> Option<std::num::NonZeroU16> {
        self.served_port
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// A node's or relationship's id as the graph carries it, with the typed id
/// it names when it is one: a stored element or a pending creation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ElementKey {
    text: String,
    id: Option<ElementId>,
}

impl ElementKey {
    /// The stored or temporary element, or None for another graph's id.
    pub fn id(&self) -> Option<ElementId> {
        self.id
    }
}

impl From<String> for ElementKey {
    fn from(text: String) -> Self {
        let id = parse_id(&text).ok();
        Self { text, id }
    }
}

impl From<&str> for ElementKey {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl std::ops::Deref for ElementKey {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl std::fmt::Display for ElementKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

/// What the inspector shows: one element of the database.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Selected {
    /// A node, by its element id.
    Node(ElementKey),
    /// A relationship, by its element id.
    Relationship(ElementKey),
    /// A node label.
    Label(String),
    /// A relationship type.
    RelationshipType(String),
}

impl Selected {
    /// The element the inspector shows for a selection on the graph: the first
    /// node, or else the first relationship. Nothing for an empty selection.
    pub fn from_graph(selection: &GraphSelection) -> Option<Self> {
        selection
            .nodes
            .first()
            .map(|id| Selected::Node(id.as_str().into()))
            .or_else(|| {
                selection
                    .relationships
                    .first()
                    .map(|id| Selected::Relationship(id.as_str().into()))
            })
    }

    /// What kind of element this is, as the inspector's caption names it.
    pub fn kind(&self) -> &'static str {
        match self {
            Selected::Node(_) => "Node",
            Selected::Relationship(_) => "Relationship",
            Selected::Label(_) => "Label",
            Selected::RelationshipType(_) => "Relationship type",
        }
    }

    /// The element's id or name.
    pub fn key(&self) -> &str {
        match self {
            Selected::Node(key) | Selected::Relationship(key) => key,
            Selected::Label(name) | Selected::RelationshipType(name) => name,
        }
    }
}

/// What the right-hand panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RightPanel {
    /// The selected element, in the database scope.
    Inspector,
    /// The global Ask panel, opened from the rail.
    Ask,
}

/// Which panels are open beside the main content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Panels {
    /// The left sidebar, inside Query.
    pub sidebar: bool,
    /// The right panel, if any.
    pub right: Option<RightPanel>,
}

/// The tab and selection the database scope shows while no database is open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct IdleView {
    tab: DatabaseTab,
    selection: SelectedElements,
}

/// Which scope, database, tab and selection are showing. The one place the
/// shell's navigation state lives.
///
/// The open databases are a [`Workspace`]. Each keeps its own tab, selection and
/// mode, and the route's tab, selection and mode are those of the database
/// showing. With no database open they are the route's own.
#[derive(Debug, Default)]
pub struct Route {
    scope: Scope,
    ask_open: bool,
    workspace: Workspace,
    idle: IdleView,
}

impl Route {
    /// The database scope with no database open, on Overview, read-only.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    /// The database showing.
    pub fn database(&self) -> Option<&DatabaseRef> {
        self.workspace.active().map(OpenDatabase::database)
    }

    /// Every open database.
    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspace
    }

    /// The mode of the database showing; read-only when none is (ADR-0006).
    pub fn mode(&self) -> Mode {
        self.workspace
            .active()
            .map_or(Mode::ReadOnlySnapshot, OpenDatabase::mode)
    }

    /// The database tab: the one showing in the database scope, and the one the
    /// database scope returns to from elsewhere.
    pub fn tab(&self) -> DatabaseTab {
        self.workspace
            .active()
            .map_or(self.idle.tab, OpenDatabase::tab)
    }

    /// The element the inspector shows: the first selected one.
    pub fn selection(&self) -> Option<&Selected> {
        self.selected_elements().first()
    }

    /// Every selected element of the database showing, in order.
    pub fn selected_elements(&self) -> &SelectedElements {
        match self.workspace.active() {
            Some(db) => db.selected_elements(),
            None => &self.idle.selection,
        }
    }

    pub fn ask_open(&self) -> bool {
        self.ask_open
    }

    /// Whether `tab` is the tab showing now.
    pub fn is_showing(&self, tab: DatabaseTab) -> bool {
        self.scope == Scope::Database && self.tab() == tab
    }

    /// Shows fleet home.
    pub fn show_fleet(&mut self) {
        self.scope = Scope::Fleet;
    }

    /// Shows the current database, on the tab it last showed.
    pub fn show_database(&mut self) {
        self.scope = Scope::Database;
    }

    /// Shows the settings page.
    pub fn show_settings(&mut self) {
        self.scope = Scope::Settings;
    }

    fn set_tab(&mut self, tab: DatabaseTab) {
        match self.workspace.active_mut() {
            Some(db) => db.set_tab(tab),
            None => self.idle.tab = tab,
        }
    }

    /// Shows `tab` of the current database.
    pub fn select_tab(&mut self, tab: DatabaseTab) {
        self.scope = Scope::Database;
        self.set_tab(tab);
    }

    /// Moves to the next tab, wrapping round. From another scope, returns to the
    /// database on the tab it last showed.
    pub fn next_tab(&mut self) {
        if self.scope == Scope::Database {
            self.set_tab(self.tab().next());
        }
        self.scope = Scope::Database;
    }

    /// Moves to the previous tab, wrapping round. From another scope, returns to
    /// the database on the tab it last showed.
    pub fn previous_tab(&mut self) {
        if self.scope == Scope::Database {
            self.set_tab(self.tab().previous());
        }
        self.scope = Scope::Database;
    }

    /// Records the mode the database showing is open in. With none open there is
    /// nothing to record.
    pub fn set_mode(&mut self, mode: Mode) {
        if let Some(db) = self.workspace.active_mut() {
            db.set_mode(mode);
        }
    }

    /// Records what is selected, for the inspector.
    pub fn select(&mut self, selection: Option<Selected>) {
        self.select_many(selection.into());
    }

    /// Records several selected elements, for the inspector's list.
    pub fn select_many(&mut self, selection: SelectedElements) {
        match self.workspace.active_mut() {
            Some(db) => db.select_many(selection),
            None => self.idle.selection = selection,
        }
    }

    /// Opens or closes the global Ask panel.
    pub fn toggle_ask(&mut self) {
        self.ask_open = !self.ask_open;
    }

    /// The breadcrumb in the database header: `Fleet` and the database's name.
    pub fn breadcrumb(&self) -> [&str; 2] {
        [
            "Fleet",
            self.database()
                .map_or("No database open", |db| db.name.as_str()),
        ]
    }

    /// Whether the left sidebar belongs to what is showing: it lives inside Query.
    pub fn has_sidebar(&self) -> bool {
        self.is_showing(DatabaseTab::Query)
    }

    /// Whether the inspector belongs to what is showing: every database tab.
    pub fn has_inspector(&self) -> bool {
        self.scope == Scope::Database
    }

    /// The panels to draw, given which ones the user collapsed. The Ask panel takes
    /// the right-hand place while it is open, in any scope.
    pub fn panels(&self, layout: &ShellLayout) -> Panels {
        let right = if self.ask_open {
            Some(RightPanel::Ask)
        } else if self.has_inspector() && !layout.inspector.collapsed {
            Some(RightPanel::Inspector)
        } else {
            None
        };
        Panels {
            sidebar: self.has_sidebar() && !layout.sidebar.collapsed,
            right,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tabs_are_the_seven_of_the_design_in_order() {
        let titles: Vec<&str> = DatabaseTab::ALL.iter().map(|t| t.title()).collect();
        assert_eq!(
            titles,
            [
                "Overview", "Query", "Ask", "Explore", "Ontology", "Schema", "Operate"
            ]
        );
        for (index, tab) in DatabaseTab::ALL.iter().enumerate() {
            assert_eq!(tab.index(), index);
            assert_eq!(DatabaseTab::from_index(index), Some(*tab));
            assert!(!tab.summary().is_empty());
        }
        assert_eq!(DatabaseTab::from_index(7), None);
    }

    #[test]
    fn every_tab_names_the_milestone_it_arrives_in() {
        assert_eq!(DatabaseTab::Overview.milestone(), Milestone::M1);
        assert_eq!(DatabaseTab::Query.milestone(), Milestone::M1);
        assert_eq!(DatabaseTab::Schema.milestone(), Milestone::M1);
        assert_eq!(DatabaseTab::Explore.milestone(), Milestone::M2);
        assert_eq!(DatabaseTab::Operate.milestone(), Milestone::M2);
        assert_eq!(DatabaseTab::Ask.milestone(), Milestone::M3);
        assert_eq!(DatabaseTab::Ontology.milestone(), Milestone::M3);
        assert_eq!(Milestone::M1.label(), "M1 · One database, read-only");
    }

    #[test]
    fn next_and_previous_wrap_round() {
        assert_eq!(DatabaseTab::Overview.next(), DatabaseTab::Query);
        assert_eq!(DatabaseTab::Operate.next(), DatabaseTab::Overview);
        assert_eq!(DatabaseTab::Overview.previous(), DatabaseTab::Operate);
        let mut tab = DatabaseTab::Schema;
        for _ in 0..DatabaseTab::ALL.len() {
            tab = tab.next();
        }
        assert_eq!(tab, DatabaseTab::Schema);
    }

    #[test]
    fn the_mode_pill_words_match_the_design() {
        let labels: Vec<&str> = Mode::ALL.iter().map(|m| m.label()).collect();
        assert_eq!(
            labels,
            [
                "Read-only · snapshot",
                "Read-only · live",
                "Remote · read-only",
                "Editing"
            ]
        );
        assert!(Mode::ReadOnlySnapshot.is_read_only());
        assert!(Mode::ReadOnlyLive.is_read_only());
        assert!(Mode::Remote.is_read_only());
        assert!(!Mode::Editing.is_read_only());
    }

    #[test]
    fn a_new_route_shows_the_database_scope_read_only() {
        let route = Route::new();
        assert_eq!(route.scope(), Scope::Database);
        assert_eq!(route.tab(), DatabaseTab::Overview);
        assert_eq!(route.mode(), Mode::ReadOnlySnapshot);
        assert!(route.database().is_none());
        assert!(route.selection().is_none());
        assert!(!route.ask_open());
        assert_eq!(route.breadcrumb(), ["Fleet", "No database open"]);
    }

    #[test]
    fn selecting_a_tab_shows_the_database() {
        let mut route = Route::new();
        route.show_fleet();
        route.select_tab(DatabaseTab::Explore);
        assert_eq!(route.scope(), Scope::Database);
        assert!(route.is_showing(DatabaseTab::Explore));
        assert!(!route.is_showing(DatabaseTab::Query));
    }

    #[test]
    fn the_database_scope_remembers_its_tab() {
        let mut route = Route::new();
        route.select_tab(DatabaseTab::Schema);
        route.show_settings();
        assert_eq!(route.scope(), Scope::Settings);
        assert!(!route.is_showing(DatabaseTab::Schema));
        route.show_database();
        assert!(route.is_showing(DatabaseTab::Schema));
    }

    #[test]
    fn next_tab_from_another_scope_returns_without_moving() {
        let mut route = Route::new();
        route.select_tab(DatabaseTab::Query);
        route.next_tab();
        assert_eq!(route.tab(), DatabaseTab::Ask);
        route.previous_tab();
        route.previous_tab();
        assert_eq!(route.tab(), DatabaseTab::Overview);
        route.show_fleet();
        route.next_tab();
        assert!(route.is_showing(DatabaseTab::Overview));
        route.show_fleet();
        route.previous_tab();
        assert!(route.is_showing(DatabaseTab::Overview));
    }

    #[test]
    fn opening_a_database_shows_it_on_overview_read_only() {
        let mut route = Route::new();
        route.select_tab(DatabaseTab::Query);
        route.set_mode(Mode::Editing); // Nothing open: nothing to record.
        assert_eq!(route.mode(), Mode::ReadOnlySnapshot);
        route.select(Some(Selected::Node("n1".into())));
        route.show_fleet();
        route
            .workspace_mut()
            .begin_open(DatabaseRef::from_path("/data/movies.rl"));
        route.show_database();
        assert_eq!(route.scope(), Scope::Database);
        assert_eq!(route.tab(), DatabaseTab::Overview);
        assert_eq!(route.mode(), Mode::ReadOnlySnapshot);
        assert!(route.selection().is_none());
        assert_eq!(route.breadcrumb(), ["Fleet", "movies.rl"]);
        assert_eq!(
            route.database().map(|db| db.path()),
            Some(Path::new("/data/movies.rl"))
        );
    }

    #[test]
    fn the_route_reads_and_writes_the_database_showing() {
        let mut route = Route::new();
        route.select_tab(DatabaseTab::Schema);
        let a = route
            .workspace_mut()
            .begin_open(DatabaseRef::from_path("/a"));
        route.select_tab(DatabaseTab::Query);
        route.select(Some(Selected::Node("a1".into())));
        route.set_mode(Mode::ReadOnlyLive);
        let b = route
            .workspace_mut()
            .begin_open(DatabaseRef::from_path("/b"));
        route.next_tab();
        route.select(Some(Selected::Label("Person".into())));
        assert_eq!(route.tab(), DatabaseTab::Query);
        assert_eq!(route.mode(), Mode::ReadOnlySnapshot);

        assert!(route.workspace_mut().activate(a));
        assert_eq!(route.tab(), DatabaseTab::Query);
        assert_eq!(route.selection(), Some(&Selected::Node("a1".into())));
        assert_eq!(route.mode(), Mode::ReadOnlyLive);
        assert_eq!(route.breadcrumb(), ["Fleet", "a"]);
        assert!(route.has_sidebar());

        assert!(route.workspace_mut().activate(b));
        assert_eq!(route.tab(), DatabaseTab::Query);
        assert_eq!(route.selection(), Some(&Selected::Label("Person".into())));

        // With every database closed, the idle view is back as it was left.
        route.workspace_mut().close(a);
        route.workspace_mut().close(b);
        assert_eq!(route.tab(), DatabaseTab::Schema);
        assert!(route.selection().is_none());
        assert_eq!(route.breadcrumb(), ["Fleet", "No database open"]);
    }

    #[test]
    fn the_graph_tabs_share_a_database_surface() {
        let graph: Vec<DatabaseTab> = DatabaseTab::ALL
            .into_iter()
            .filter(|tab| tab.shows_graph())
            .collect();
        assert_eq!(
            graph,
            [
                DatabaseTab::Overview,
                DatabaseTab::Query,
                DatabaseTab::Ask,
                DatabaseTab::Explore,
                DatabaseTab::Ontology
            ]
        );
    }

    #[test]
    fn a_database_is_named_after_its_file_or_folder() {
        assert_eq!(DatabaseRef::from_path("/a/b/graph.rl").name, "graph.rl");
        assert_eq!(DatabaseRef::from_path("/a/b/store").name, "store");
        assert_eq!(DatabaseRef::from_path("/").name, "/");
    }

    #[test]
    fn the_selection_is_kept_across_tabs() {
        let mut route = Route::new();
        route.select(Some(Selected::Label("Person".into())));
        route.select_tab(DatabaseTab::Schema);
        assert_eq!(route.selection(), Some(&Selected::Label("Person".into())));
        route.select(None);
        assert_eq!(route.selection(), None);
    }

    #[test]
    fn a_graph_selection_selects_its_first_node_or_relationship() {
        let mut selection = GraphSelection::default();
        assert_eq!(Selected::from_graph(&selection), None);
        selection.relationships = vec!["r1".into(), "r2".into()];
        assert_eq!(
            Selected::from_graph(&selection),
            Some(Selected::Relationship("r1".into()))
        );
        selection.nodes = vec!["n7".into()];
        let selected = Selected::from_graph(&selection).unwrap();
        assert_eq!(selected, Selected::Node("n7".into()));
        assert_eq!((selected.kind(), selected.key()), ("Node", "n7"));
        assert_eq!(
            Selected::RelationshipType("ACTED_IN".into()).kind(),
            "Relationship type"
        );
    }

    #[test]
    fn the_sidebar_lives_inside_query_and_the_inspector_in_the_database() {
        let layout = ShellLayout::default();
        let mut route = Route::new();
        assert_eq!(
            route.panels(&layout),
            Panels {
                sidebar: false,
                right: Some(RightPanel::Inspector)
            }
        );
        route.select_tab(DatabaseTab::Query);
        assert!(route.panels(&layout).sidebar);
        route.show_fleet();
        assert_eq!(
            route.panels(&layout),
            Panels {
                sidebar: false,
                right: None
            }
        );
        route.show_settings();
        assert_eq!(route.panels(&layout).right, None);
    }

    #[test]
    fn collapsed_panels_are_not_drawn() {
        let mut layout = ShellLayout::default();
        layout.sidebar.collapsed = true;
        layout.inspector.collapsed = true;
        let mut route = Route::new();
        route.select_tab(DatabaseTab::Query);
        assert_eq!(
            route.panels(&layout),
            Panels {
                sidebar: false,
                right: None
            }
        );
        // Still offered, so the header can show the buttons that restore them.
        assert!(route.has_sidebar());
        assert!(route.has_inspector());
    }

    #[test]
    fn the_ask_panel_takes_the_right_in_any_scope() {
        let mut layout = ShellLayout::default();
        layout.inspector.collapsed = true;
        let mut route = Route::new();
        route.toggle_ask();
        assert_eq!(route.panels(&layout).right, Some(RightPanel::Ask));
        route.show_fleet();
        assert_eq!(route.panels(&layout).right, Some(RightPanel::Ask));
        route.toggle_ask();
        assert_eq!(route.panels(&layout).right, None);
    }
}
