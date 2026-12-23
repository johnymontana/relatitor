//! The action registry: every action the app can run, with its id, title,
//! shortcuts, where it is enabled and what it maps to in Relate (ADR-0007,
//! ADR-0050). The command palette and the shortcut reference (issue #36) draw this
//! list; the key bindings the app installs are built from it.
//!
//! An issue that adds an action registers it here: a provider function of its own
//! that calls [`ActionRegistry::register`], and one line in [`PROVIDERS`]. It adds
//! the action's row to `docs/design/cli-map.md` in the same pull request.
//!
//! Registration checks the keys (ADR-0010). A shortcut with no key context must be
//! a command shortcut ([`keys::is_command`]), so a plain key is bound only inside a
//! component's key context. Two actions cannot share the same keys in the same
//! context.
//!
//! The registry is plain data: it is built, listed and searched without a window.

use std::fmt;
use std::sync::OnceLock;

use gpui::{Action, KeyBinding, Keystroke};
use relatitor_core::shell::{Route, Scope};

use super::palette::OpenPalette;
use super::{
    NextTab, PreviousTab, ShowAsk, ShowDatabase, ShowExplore, ShowFleet, ShowOntology, ShowOperate,
    ShowOverview, ShowQuery, ShowSchema, ShowSettings, ShowShortcuts, ToggleAsk, ToggleInspector,
    ToggleSidebar, UseAutoTheme, UseDarkTheme, UseLightTheme, keys,
};
use crate::graph::keys as key_scoping;

/// `keys` with the platform's command modifier in front: Cmd on macOS, Ctrl
/// elsewhere. (GPUI's `secondary-` needs the platform at parse time, which
/// `KeyBinding::new` does not give it.)
#[cfg(target_os = "macos")]
macro_rules! command {
    ($keys:literal) => {
        concat!("cmd-", $keys)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! command {
    ($keys:literal) => {
        concat!("ctrl-", $keys)
    };
}

/// One way to run an action from the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    /// The keystrokes as a key binding writes them, such as `cmd-2`; several
    /// keystrokes are separated by spaces.
    pub keys: &'static str,
    /// The key context the binding is scoped to. None is global, which only a
    /// command shortcut may be (ADR-0010).
    pub context: Option<&'static str>,
    /// The keys as a tooltip or the palette shows them on this platform, such as
    /// `⌘2` or `Ctrl+2`.
    pub label: &'static str,
}

/// Where an action is enabled: what must be showing for it to do something. This
/// is not the key context; that belongs to each [`Shortcut`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionScope {
    /// Everywhere.
    Always,
    /// Fleet home, including the first launch with no open databases.
    Fleet,
    /// A locked store has a second way to open.
    Locked,
    /// While a database is showing.
    Database,
    /// While the left sidebar belongs to what is showing (the Query tab).
    Sidebar,
    /// While the inspector belongs to what is showing (every database tab).
    Inspector,
}

impl ActionScope {
    /// Whether an action with this scope is enabled while `route` is showing.
    pub fn applies(self, route: &Route) -> bool {
        match self {
            ActionScope::Always => true,
            ActionScope::Fleet => super::home::showing(route),
            ActionScope::Locked => super::remote::locked(route).is_some(),
            ActionScope::Database => route.scope() == Scope::Database,
            ActionScope::Sidebar => route.has_sidebar(),
            ActionScope::Inspector => route.has_inspector(),
        }
    }
}

/// What an action does in Relate (ADR-0007).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapsTo {
    /// A Relate CLI command, Cypher statement or procedure, as
    /// `docs/design/cli-map.md` writes it.
    Relate(&'static str),
    /// Changes only the app's view, such as a tab or a panel, and runs nothing in
    /// Relate. Listed in the app-only table of `docs/design/cli-map.md`.
    AppOnly,
}

/// One registered action.
pub struct ActionEntry {
    /// A stable id, `area.verb_noun`, such as `shell.show_query`.
    pub id: &'static str,
    /// The title the palette shows, such as "Show the Query tab".
    pub title: &'static str,
    /// The keys that run it. The first is the one shown in tooltips and the
    /// palette.
    pub shortcuts: Vec<Shortcut>,
    /// Where it is enabled.
    pub scope: ActionScope,
    /// What it maps to in Relate.
    pub maps_to: MapsTo,
    build: fn() -> Box<dyn Action>,
    bind: fn(&'static str, Option<&'static str>) -> KeyBinding,
}

impl ActionEntry {
    /// An entry for the GPUI action `A`, with no shortcut yet.
    pub fn new<A: Action + Default>(
        id: &'static str,
        title: &'static str,
        scope: ActionScope,
        maps_to: MapsTo,
    ) -> Self {
        Self {
            id,
            title,
            shortcuts: Vec::new(),
            scope,
            maps_to,
            build: || Box::new(A::default()),
            bind: |keys, context| KeyBinding::new(keys, A::default(), context),
        }
    }

    /// Adds a shortcut: `keys` as a key binding writes them, the key `context` it
    /// is scoped to (None for a global command shortcut), and the `label` shown.
    pub fn shortcut(
        mut self,
        keys: &'static str,
        context: Option<&'static str>,
        label: &'static str,
    ) -> Self {
        self.shortcuts.push(Shortcut {
            keys,
            context,
            label,
        });
        self
    }

    /// The shortcut shown in tooltips and the palette, if any.
    pub fn primary_shortcut(&self) -> Option<&Shortcut> {
        self.shortcuts.first()
    }

    /// A new instance of the GPUI action this entry runs, for dispatch.
    pub fn action(&self) -> Box<dyn Action> {
        (self.build)()
    }

    fn key_bindings(&self) -> impl Iterator<Item = KeyBinding> + '_ {
        self.shortcuts
            .iter()
            .map(|shortcut| (self.bind)(shortcut.keys, shortcut.context))
    }
}

impl fmt::Debug for ActionEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActionEntry")
            .field("id", &self.id)
            .field("title", &self.title)
            .field("shortcuts", &self.shortcuts)
            .field("scope", &self.scope)
            .field("maps_to", &self.maps_to)
            .finish_non_exhaustive()
    }
}

/// Why an action could not be registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    /// Another action already has this id.
    DuplicateId(&'static str),
    /// Another action already has these keys in this key context.
    DuplicateShortcut {
        keys: String,
        context: Option<&'static str>,
        first: &'static str,
        second: &'static str,
    },
    /// A shortcut with no key context is a plain key (ADR-0010).
    UnscopedPlainKey {
        id: &'static str,
        keys: &'static str,
    },
    /// The keys do not parse as keystrokes.
    BadKeys {
        id: &'static str,
        keys: &'static str,
    },
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegistryError::DuplicateId(id) => write!(f, "the action id {id} is registered twice"),
            RegistryError::DuplicateShortcut {
                keys,
                context,
                first,
                second,
            } => write!(
                f,
                "{second} has the shortcut {keys} in {}, which {first} already has",
                context.map_or("no key context".to_string(), |c| format!(
                    "the {c} key context"
                ))
            ),
            RegistryError::UnscopedPlainKey { id, keys } => write!(
                f,
                "{id} binds the plain key {keys} with no key context; \
                 plain keys need one (ADR-0010)"
            ),
            RegistryError::BadKeys { id, keys } => {
                write!(
                    f,
                    "{id} has the shortcut {keys:?}, which is not a keystroke"
                )
            }
        }
    }
}

impl std::error::Error for RegistryError {}

/// Every registered action, in the order it was registered.
#[derive(Debug, Default)]
pub struct ActionRegistry {
    entries: Vec<ActionEntry>,
}

impl ActionRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `entry`, after checking its id and its shortcuts.
    pub fn register(&mut self, entry: ActionEntry) -> Result<(), RegistryError> {
        if self.get(entry.id).is_some() {
            return Err(RegistryError::DuplicateId(entry.id));
        }
        // This entry's shortcuts so far, as (context, normalized keys).
        let mut own: Vec<(Option<&str>, String)> = Vec::with_capacity(entry.shortcuts.len());
        for shortcut in &entry.shortcuts {
            let keys = normalize(entry.id, shortcut)?;
            let same =
                |context: Option<&str>, other: &str| context == shortcut.context && other == keys;
            let first = self
                .entries
                .iter()
                .find(|other| {
                    other.shortcuts.iter().any(|s| {
                        normalize(other.id, s).is_ok_and(|other_keys| same(s.context, &other_keys))
                    })
                })
                .map(|other| other.id)
                .or_else(|| {
                    own.iter()
                        .any(|(context, other)| same(*context, other))
                        .then_some(entry.id)
                });
            if let Some(first) = first {
                return Err(RegistryError::DuplicateShortcut {
                    keys,
                    context: shortcut.context,
                    first,
                    second: entry.id,
                });
            }
            own.push((shortcut.context, keys));
        }
        self.entries.push(entry);
        Ok(())
    }

    /// Every action, in registration order.
    pub fn all(&self) -> &[ActionEntry] {
        &self.entries
    }

    /// The action with this id.
    pub fn get(&self, id: &str) -> Option<&ActionEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// The actions enabled while `route` is showing, in registration order.
    pub fn enabled_in<'a>(&'a self, route: &'a Route) -> impl Iterator<Item = &'a ActionEntry> {
        self.entries
            .iter()
            .filter(move |entry| entry.scope.applies(route))
    }

    /// The keys shown for action `id` in tooltips, hints and the palette: its
    /// first shortcut's label, if it has one. Hints read their keys from here, so
    /// a shortcut is written in one place.
    pub fn shortcut_label(&self, id: &str) -> Option<&'static str> {
        self.get(id)?
            .primary_shortcut()
            .map(|shortcut| shortcut.label)
    }

    /// A GPUI key binding for every shortcut of action `id`; none for an unknown
    /// id. `main.rs` binds Quit's this way, for every run mode.
    pub fn bindings_for(&self, id: &str) -> Vec<KeyBinding> {
        self.get(id)
            .map(|entry| entry.key_bindings().collect())
            .unwrap_or_default()
    }

    /// The actions whose title contains `query`, ignoring case: titles that start
    /// with it first, then the rest, each in registration order. An empty query
    /// finds every action. The palette ranks with
    /// [`relatitor_core::shell::palette::rank`], which also lists databases.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn search(&self, query: &str) -> Vec<&ActionEntry> {
        let query = query.trim().to_lowercase();
        let (mut prefix, rest): (Vec<_>, Vec<_>) = self
            .entries
            .iter()
            .filter_map(|entry| {
                let title = entry.title.to_lowercase();
                title
                    .find(&query)
                    .map(|at| (entry, at == 0 || query.is_empty()))
            })
            .partition(|(_, starts)| *starts);
        prefix.extend(rest);
        prefix.into_iter().map(|(entry, _)| entry).collect()
    }

    /// A GPUI key binding for every shortcut of every action.
    pub fn key_bindings(&self) -> Vec<KeyBinding> {
        self.entries
            .iter()
            .flat_map(ActionEntry::key_bindings)
            .collect()
    }
}

/// The keys of `shortcut` in one spelling, so that `cmd-shift-z` and
/// `shift-cmd-z` compare equal; or why they are not allowed without a context.
fn normalize(id: &'static str, shortcut: &Shortcut) -> Result<String, RegistryError> {
    let bad = || RegistryError::BadKeys {
        id,
        keys: shortcut.keys,
    };
    let mut names = Vec::new();
    for source in shortcut.keys.split_whitespace() {
        let keystroke = Keystroke::parse(source).map_err(|_| bad())?;
        if keystroke.key.is_empty() {
            return Err(bad());
        }
        if shortcut.context.is_none() && !key_scoping::is_command(&keystroke) {
            return Err(RegistryError::UnscopedPlainKey {
                id,
                keys: shortcut.keys,
            });
        }
        names.push(key_scoping::name(&keystroke));
    }
    if names.is_empty() {
        return Err(bad());
    }
    Ok(names.join(" "))
}

/// Registers one area's actions. Each issue that adds actions writes one and lists
/// it in [`PROVIDERS`].
pub type Provider = fn(&mut ActionRegistry) -> Result<(), RegistryError>;

/// Every provider, in the order its actions are registered.
pub const PROVIDERS: &[Provider] = &[
    shell_actions,
    app_actions,
    super::about::register_actions,
    super::provider_settings::register_actions,
    super::images::register_actions,
    super::limits::register_actions,
    crate::ui::code_editor::register_actions,
    // At the same depth GPUI tries the last binding first. The composer
    // must consume Cmd/Ctrl-Enter ahead of the global Run shortcut.
    super::tabs::ask::register_actions,
    super::tabs::query::views::table::register_actions,
    super::tabs::register_query_actions,
    super::tabs::query::views::graph::register_actions,
    super::surfaces::register_actions,
    super::graph_popup::register_actions,
    super::edit::canvas::register_actions,
    crate::shell::inspector::register_actions,
    crate::shell::inspector::fields::register_actions,
    crate::shell::inspector::register_similar_actions,
    crate::shell::inspector::register_schema_link_actions,
    super::tabs::query::history::register_actions,
    super::tabs::query::sidebar::register_actions,
    super::tabs::query::sidebar::row_menu::register_actions,
    super::open::register_actions,
    super::remote::register_actions,
    super::edit::register_actions,
    super::edit::register_problem_actions,
    super::edit::review::register_actions,
    super::edit::review::register_list_actions,
    super::edit::review::committed::register_actions,
    super::edit::review::recovery::register_actions,
    super::edit::bulk::register_actions,
    super::home::register_actions,
    super::home::table::register_actions,
    super::home::context::register_actions,
    super::home::review::register_actions,
    super::home::demo_workspace::register_actions,
    super::home::investigation::register_actions,
    super::home::investigation::clarification::register_actions,
    super::home::investigation::fields::register_actions,
    super::home::investigation::retrievals::register_actions,
    super::edit::convert::register_actions,
    super::home::across::register_actions,
    super::home::across::export::register_actions,
    super::home::maintenance::register_actions,
    super::home::compare::register_actions,
    super::home::compose::register_actions,
    super::home::content::register_actions,
    super::tabs::query::namespace::register_actions,
    super::tabs::register_overview_actions,
    super::tabs::register_findings_actions,
    super::tabs::ontology::register_actions,
    super::tabs::ontology::draft::register_actions,
    super::tabs::ontology::drift::register_actions,
    super::tabs::register_explore_actions,
    super::tabs::register_operate_actions,
    super::tabs::register_navigation,
    super::tabs::register_map_actions,
    super::tabs::reader::register_actions,
    super::tabs::vectors::register_actions,
];

/// The app's actions, built once from [`PROVIDERS`].
///
/// # Panics
///
/// If a provider's action does not register, with the reason. The unit tests
/// build the registry, so this is caught before the app starts.
pub fn registry() -> &'static ActionRegistry {
    static REGISTRY: OnceLock<ActionRegistry> = OnceLock::new();
    REGISTRY.get_or_init(|| build(PROVIDERS).unwrap_or_else(|err| panic!("{err}")))
}

/// A registry with the actions of `providers`.
pub fn build(providers: &[Provider]) -> Result<ActionRegistry, RegistryError> {
    let mut registry = ActionRegistry::new();
    for provider in providers {
        provider(&mut registry)?;
    }
    Ok(registry)
}

/// The shell's navigation: tabs, scopes and panels. Each changes only what the
/// window shows, so none maps to a Relate command. Each shortcut has a modifier,
/// so each is global (ADR-0010).
fn shell_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::{Always, Inspector, Sidebar};
    use MapsTo::AppOnly;

    r.register(
        ActionEntry::new::<ShowOverview>(
            "shell.show_overview",
            "Show the Overview tab",
            Always,
            AppOnly,
        )
        .shortcut(command!("1"), None, keys("⌘1", "Ctrl+1")),
    )?;
    r.register(
        ActionEntry::new::<ShowQuery>("shell.show_query", "Show the Query tab", Always, AppOnly)
            .shortcut(command!("2"), None, keys("⌘2", "Ctrl+2")),
    )?;
    r.register(
        ActionEntry::new::<ShowAsk>("shell.show_ask", "Show the Ask tab", Always, AppOnly)
            .shortcut(command!("3"), None, keys("⌘3", "Ctrl+3")),
    )?;
    r.register(
        ActionEntry::new::<ShowExplore>(
            "shell.show_explore",
            "Show the Explore tab",
            Always,
            AppOnly,
        )
        .shortcut(command!("4"), None, keys("⌘4", "Ctrl+4")),
    )?;
    r.register(
        ActionEntry::new::<ShowOntology>(
            "shell.show_ontology",
            "Show the Ontology tab",
            Always,
            AppOnly,
        )
        .shortcut(command!("5"), None, keys("⌘5", "Ctrl+5")),
    )?;
    r.register(
        ActionEntry::new::<ShowSchema>("shell.show_schema", "Show the Schema tab", Always, AppOnly)
            .shortcut(command!("6"), None, keys("⌘6", "Ctrl+6")),
    )?;
    r.register(
        ActionEntry::new::<ShowOperate>(
            "shell.show_operate",
            "Show the Operate tab",
            Always,
            AppOnly,
        )
        .shortcut(command!("7"), None, keys("⌘7", "Ctrl+7")),
    )?;
    r.register(
        ActionEntry::new::<NextTab>(
            "shell.next_tab",
            "Show the next database tab",
            Always,
            AppOnly,
        )
        .shortcut("ctrl-tab", None, "Ctrl+Tab")
        .shortcut(command!("alt-right"), None, keys("⌥⌘→", "Ctrl+Alt+Right")),
    )?;
    r.register(
        ActionEntry::new::<PreviousTab>(
            "shell.previous_tab",
            "Show the previous database tab",
            Always,
            AppOnly,
        )
        .shortcut("ctrl-shift-tab", None, "Ctrl+Shift+Tab")
        .shortcut(command!("alt-left"), None, keys("⌥⌘←", "Ctrl+Alt+Left")),
    )?;
    r.register(ActionEntry::new::<ShowFleet>(
        "shell.show_fleet",
        "Show fleet home",
        Always,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<ShowDatabase>(
        "shell.show_database",
        "Show the current database",
        Always,
        AppOnly,
    ))?;
    r.register(
        ActionEntry::new::<ShowSettings>(
            "shell.show_settings",
            "Show the settings page",
            Always,
            AppOnly,
        )
        .shortcut(command!(","), None, keys("⌘,", "Ctrl+,")),
    )?;
    r.register(ActionEntry::new::<ToggleAsk>(
        "shell.toggle_ask",
        "Open or close the global Ask panel",
        Always,
        AppOnly,
    ))?;
    r.register(
        ActionEntry::new::<ToggleSidebar>(
            "shell.toggle_sidebar",
            "Collapse or restore the left sidebar",
            Sidebar,
            AppOnly,
        )
        .shortcut(command!("b"), None, keys("⌘B", "Ctrl+B")),
    )?;
    r.register(
        ActionEntry::new::<ToggleInspector>(
            "shell.toggle_inspector",
            "Collapse or restore the inspector",
            Inspector,
            AppOnly,
        )
        .shortcut(command!("alt-b"), None, keys("⌥⌘B", "Ctrl+Alt+B")),
    )?;
    Ok(())
}

/// The actions `main.rs` binds for every run mode, not only the main window.
/// [`super::key_bindings`] leaves them out, so they are bound once.
pub const APP_WIDE: &[&str] = &["app.quit"];

/// The app's own actions: the command palette, the theme, the shortcut
/// reference and Quit. None runs anything in Relate.
///
/// Quit has ⌘Q on macOS. On Windows and Linux it has no shortcut: closing the
/// window quits there, and a Ctrl+Q beside Ctrl+W is easy to press by mistake
/// (issue #149).
fn app_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Always;
    use MapsTo::AppOnly;

    // A command shortcut with no key context, so it opens the palette while the
    // graph page has the keyboard too (ADR-0010).
    r.register(
        ActionEntry::new::<OpenPalette>(
            "palette.open",
            "Open the command palette",
            Always,
            AppOnly,
        )
        .shortcut(command!("k"), None, keys("⌘K", "Ctrl+K")),
    )?;
    r.register(ActionEntry::new::<UseAutoTheme>(
        "app.theme_auto",
        "Follow the system theme",
        Always,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<UseDarkTheme>(
        "app.theme_dark",
        "Use the dark theme",
        Always,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<UseLightTheme>(
        "app.theme_light",
        "Use the light theme",
        Always,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<ShowShortcuts>(
        "app.show_shortcuts",
        "Show the keyboard shortcuts",
        Always,
        AppOnly,
    ))?;
    let quit = ActionEntry::new::<crate::Quit>("app.quit", "Quit Relatitor", Always, AppOnly);
    #[cfg(target_os = "macos")]
    let quit = quit.shortcut("cmd-q", None, "⌘Q");
    r.register(quit)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use gpui::actions;

    use super::*;

    actions!(registry_tests, [First, Second]);

    fn entry<A: Action + Default>(id: &'static str) -> ActionEntry {
        ActionEntry::new::<A>(id, id, ActionScope::Always, MapsTo::AppOnly)
    }

    /// The bindings as `(keys, context, action name)`.
    fn described(bindings: &[KeyBinding]) -> Vec<(String, bool, &'static str)> {
        bindings
            .iter()
            .map(|b| {
                let keys = b
                    .keystrokes()
                    .iter()
                    .map(|k| key_scoping::name(k.inner()))
                    .collect::<Vec<_>>()
                    .join(" ");
                (keys, b.predicate().is_some(), b.action().name())
            })
            .collect()
    }

    #[test]
    fn the_registry_builds() {
        let built = build(PROVIDERS).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(build(&[shell_actions]).unwrap().all().len(), 15);
        assert!(built.all().len() > 15);
        assert_eq!(registry().all().len(), built.all().len());
    }

    #[test]
    fn every_shell_binding_is_still_produced() {
        // The list `shell::key_bindings` wrote by hand before the registry.
        let expected = [
            KeyBinding::new(command!("1"), ShowOverview, None),
            KeyBinding::new(command!("2"), ShowQuery, None),
            KeyBinding::new(command!("3"), ShowAsk, None),
            KeyBinding::new(command!("4"), ShowExplore, None),
            KeyBinding::new(command!("5"), ShowOntology, None),
            KeyBinding::new(command!("6"), ShowSchema, None),
            KeyBinding::new(command!("7"), ShowOperate, None),
            KeyBinding::new("ctrl-tab", NextTab, None),
            KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
            KeyBinding::new(command!("alt-right"), NextTab, None),
            KeyBinding::new(command!("alt-left"), PreviousTab, None),
            KeyBinding::new(command!(","), ShowSettings, None),
            KeyBinding::new(command!("b"), ToggleSidebar, None),
            KeyBinding::new(command!("alt-b"), ToggleInspector, None),
        ];
        let mut want = described(&expected);
        let mut got = described(&super::super::key_bindings());
        got.retain(|(_, _, action)| action.starts_with("shell::"));
        want.sort();
        got.sort();
        assert_eq!(got, want);
    }

    #[test]
    fn a_duplicate_shortcut_in_one_context_fails() {
        let mut registry = ActionRegistry::new();
        registry
            .register(entry::<First>("test.first").shortcut("cmd-j", None, "⌘J"))
            .unwrap();
        let err = registry
            .register(entry::<Second>("test.second").shortcut("cmd-j", None, "⌘J"))
            .unwrap_err();
        assert_eq!(
            err,
            RegistryError::DuplicateShortcut {
                keys: "cmd-j".into(),
                context: None,
                first: "test.first",
                second: "test.second",
            }
        );
        assert_eq!(registry.all().len(), 1, "a failed entry is not added");
    }

    #[test]
    fn a_duplicate_is_found_whatever_order_the_modifiers_are_written_in() {
        let mut registry = ActionRegistry::new();
        registry
            .register(entry::<First>("test.first").shortcut("cmd-shift-z", None, ""))
            .unwrap();
        let err = registry
            .register(entry::<Second>("test.second").shortcut("shift-cmd-z", None, ""))
            .unwrap_err();
        assert!(matches!(err, RegistryError::DuplicateShortcut { .. }));
    }

    #[test]
    fn one_action_cannot_list_the_same_shortcut_twice() {
        let err = ActionRegistry::new()
            .register(
                entry::<First>("test.first")
                    .shortcut("enter", Some("Editor"), "↵")
                    .shortcut("enter", Some("Editor"), "↵"),
            )
            .unwrap_err();
        assert!(matches!(
            err,
            RegistryError::DuplicateShortcut {
                first: "test.first",
                second: "test.first",
                ..
            }
        ));
    }

    #[test]
    fn the_same_keys_in_two_contexts_pass() {
        let mut registry = ActionRegistry::new();
        registry
            .register(entry::<First>("test.first").shortcut("enter", Some("Editor"), "↵"))
            .unwrap();
        registry
            .register(entry::<Second>("test.second").shortcut("enter", Some("Table"), "↵"))
            .unwrap();
        registry
            .register(entry::<First>("test.third").shortcut("cmd-j", Some("Editor"), "⌘J"))
            .unwrap();
        registry
            .register(entry::<Second>("test.fourth").shortcut("cmd-j", None, "⌘J"))
            .unwrap();
        assert_eq!(registry.key_bindings().len(), 4);
    }

    #[test]
    fn an_unscoped_plain_key_fails() {
        for keys in ["backspace", "a", "shift-left", "alt-b", "cmd-k backspace"] {
            let err = ActionRegistry::new()
                .register(entry::<First>("test.first").shortcut(keys, None, ""))
                .unwrap_err();
            assert_eq!(
                err,
                RegistryError::UnscopedPlainKey {
                    id: "test.first",
                    keys
                },
                "{keys}"
            );
        }
    }

    #[test]
    fn a_plain_key_in_a_context_passes() {
        let mut registry = ActionRegistry::new();
        for (id, keys) in [("t.a", "backspace"), ("t.b", "a"), ("t.c", "shift-left")] {
            registry
                .register(entry::<First>(id).shortcut(keys, Some("Editor"), ""))
                .unwrap();
        }
    }

    #[test]
    fn bad_keys_fail() {
        for keys in ["cmd-", "cmd-a-b", ""] {
            let err = ActionRegistry::new()
                .register(entry::<First>("test.first").shortcut(keys, Some("Editor"), ""))
                .unwrap_err();
            assert_eq!(
                err,
                RegistryError::BadKeys {
                    id: "test.first",
                    keys
                },
                "{keys:?}"
            );
        }
    }

    #[test]
    fn a_duplicate_id_fails() {
        let mut registry = ActionRegistry::new();
        registry.register(entry::<First>("test.same")).unwrap();
        assert_eq!(
            registry.register(entry::<Second>("test.same")),
            Err(RegistryError::DuplicateId("test.same"))
        );
    }

    #[test]
    fn errors_read_as_sentences() {
        let err = RegistryError::UnscopedPlainKey {
            id: "x.delete",
            keys: "backspace",
        };
        assert!(err.to_string().contains("ADR-0010"));
    }

    #[test]
    fn search_finds_by_title_ignoring_case() {
        // A registry of its own, so actions added later cannot change the answer.
        let registry = build(&[shell_actions]).unwrap();
        let ids = |query| -> Vec<_> { registry.search(query).iter().map(|e| e.id).collect() };
        assert_eq!(ids("query"), ["shell.show_query"]);
        assert_eq!(ids("QUERY"), ["shell.show_query"]);
        assert_eq!(ids("  Query Tab "), ["shell.show_query"]);
        assert_eq!(ids("").len(), registry.all().len());
        assert!(ids("no such action").is_empty());
        // The app's registry finds it too, among whatever else says "query".
        let app: Vec<_> = super::registry()
            .search("query tab")
            .iter()
            .map(|e| e.id)
            .collect();
        assert!(app.contains(&"shell.show_query"), "{app:?}");
    }

    #[test]
    fn shortcut_labels_and_bindings_come_from_the_entry() {
        let registry = registry();
        assert_eq!(
            registry.shortcut_label("shell.show_settings"),
            Some(keys("⌘,", "Ctrl+,"))
        );
        assert_eq!(
            registry.shortcut_label("palette.open"),
            Some(keys("⌘K", "Ctrl+K"))
        );
        assert_eq!(registry.shortcut_label("shell.show_fleet"), None);
        assert_eq!(registry.shortcut_label("no.such_action"), None);
        let previous = registry.bindings_for("shell.previous_tab");
        assert_eq!(previous.len(), 2);
        assert!(registry.bindings_for("no.such_action").is_empty());
    }

    /// Issue #149: Quit is registered, with ⌘Q on macOS and no shortcut
    /// elsewhere, and is bound from here.
    #[test]
    fn quit_is_registered_with_the_platform_shortcut() {
        let quit = registry().get("app.quit").expect("app.quit");
        assert_eq!(quit.action().name(), crate::Quit.name());
        assert_eq!(quit.maps_to, MapsTo::AppOnly);
        let bindings = described(&registry().bindings_for("app.quit"));
        if cfg!(target_os = "macos") {
            assert_eq!(bindings, [("cmd-q".to_string(), false, "relatitor::Quit")]);
        } else {
            assert!(bindings.is_empty(), "{bindings:?}");
        }
        // Bound once, by main.rs, not again by the main window.
        let window = described(&super::super::key_bindings());
        assert!(
            window
                .iter()
                .all(|(_, _, action)| *action != "relatitor::Quit")
        );
    }

    /// ADR-0010: the palette opens while the graph page has the keyboard, which
    /// lets only command shortcuts with no key context through.
    #[test]
    fn the_palette_shortcut_is_a_global_command_shortcut() {
        let entry = registry().get("palette.open").expect("palette.open");
        let shortcut = entry.primary_shortcut().expect("a shortcut");
        assert_eq!(shortcut.context, None);
        assert_eq!(shortcut.keys, command!("k"));
        for keys in shortcut.keys.split_whitespace() {
            assert!(key_scoping::is_command(&Keystroke::parse(keys).unwrap()));
        }
    }

    #[test]
    fn the_app_actions_are_registered_and_change_only_the_app() {
        for id in [
            "palette.open",
            "app.theme_auto",
            "app.theme_dark",
            "app.theme_light",
            "app.show_shortcuts",
            "app.quit",
        ] {
            let entry = registry().get(id).unwrap_or_else(|| panic!("{id}"));
            assert_eq!(entry.maps_to, MapsTo::AppOnly, "{id}");
            assert_eq!(entry.scope, ActionScope::Always, "{id}");
        }
    }

    #[test]
    fn search_puts_title_prefixes_first() {
        let mut registry = ActionRegistry::new();
        for (id, title) in [
            ("t.a", "Run the query"),
            ("t.b", "Query history"),
            ("t.c", "Explain the query"),
        ] {
            registry
                .register(ActionEntry::new::<First>(
                    id,
                    title,
                    ActionScope::Always,
                    MapsTo::AppOnly,
                ))
                .unwrap();
        }
        let ids: Vec<_> = registry.search("query").iter().map(|e| e.id).collect();
        assert_eq!(ids, ["t.b", "t.a", "t.c"]);
    }

    #[test]
    fn enabled_actions_follow_the_route() {
        let registry = registry();
        let enabled =
            |route: &Route| -> Vec<&str> { registry.enabled_in(route).map(|e| e.id).collect() };

        let mut route = Route::new(); // Overview: the inspector, no sidebar.
        let overview = enabled(&route);
        assert!(overview.contains(&"shell.toggle_inspector"));
        assert!(!overview.contains(&"shell.toggle_sidebar"));

        route.select_tab(relatitor_core::shell::DatabaseTab::Query);
        let query = enabled(&route);
        assert!(query.contains(&"shell.toggle_sidebar"));
        assert!(!query.contains(&"database.connect_served"));
        assert_eq!(
            query.len(),
            registry
                .all()
                .iter()
                .filter(|e| e.scope != ActionScope::Locked)
                .count()
        );

        let path = std::path::PathBuf::from("locked.rl");
        let id = route
            .workspace_mut()
            .begin_open(relatitor_core::shell::DatabaseRef::from_path(&path));
        let _ = route.workspace_mut().finish_open(
            id,
            Err(relatitor_core::session::SessionError::Locked { path }),
        );
        assert!(enabled(&route).contains(&"database.connect_served"));
        route.show_fleet();
        let fleet = enabled(&route);
        assert!(!fleet.contains(&"shell.toggle_inspector"));
        assert!(!fleet.contains(&"shell.toggle_sidebar"));
        assert!(fleet.contains(&"shell.show_settings"));
    }

    #[test]
    fn scopes_apply_where_they_say() {
        let mut route = Route::new();
        assert!(ActionScope::Database.applies(&route));
        assert!(ActionScope::Always.applies(&route));
        route.show_settings();
        assert!(!ActionScope::Database.applies(&route));
        assert!(!ActionScope::Inspector.applies(&route));
        assert!(!ActionScope::Sidebar.applies(&route));
        assert!(ActionScope::Always.applies(&route));
    }

    #[test]
    fn each_entry_runs_its_own_action() {
        let registry = registry();
        let query = registry.get("shell.show_query").unwrap();
        assert_eq!(query.action().name(), ShowQuery.name());
        assert_eq!(query.primary_shortcut().unwrap().keys, command!("2"));
        assert!(registry.get("shell.no_such_action").is_none());
        for entry in registry.all() {
            assert!(!entry.title.is_empty(), "{}", entry.id);
            for shortcut in &entry.shortcuts {
                assert!(!shortcut.label.is_empty(), "{}", entry.id);
            }
        }
    }

    /// The actions in `entries` that `map`, the text of `docs/design/cli-map.md`,
    /// does not list: an app-only action needs its id in the app-only table, and an
    /// action that maps to Relate needs its command somewhere in the file.
    fn missing_from_cli_map<'a>(entries: &'a [ActionEntry], map: &str) -> Vec<&'a str> {
        let app_only = map
            .split_once("## Actions that change only the app's view")
            .map_or("", |(_, table)| table);
        entries
            .iter()
            .filter(|entry| match entry.maps_to {
                MapsTo::AppOnly => !app_only.contains(&format!("`{}`", entry.id)),
                MapsTo::Relate(command) => !map.contains(command),
            })
            .map(|entry| entry.id)
            .collect()
    }

    /// ADR-0007, ADR-0050: every action has its row in `docs/design/cli-map.md`.
    #[test]
    fn every_action_is_in_the_cli_map() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/design/cli-map.md");
        let map = std::fs::read_to_string(path).expect("docs/design/cli-map.md");
        let missing = missing_from_cli_map(registry().all(), &map);
        assert!(
            missing.is_empty(),
            "add these actions to docs/design/cli-map.md: {missing:?}"
        );
    }

    #[test]
    fn the_cli_map_check_reads_both_kinds_of_row() {
        let mut registry = ActionRegistry::new();
        registry
            .register(ActionEntry::new::<First>(
                "query.run",
                "Run the query",
                ActionScope::Database,
                MapsTo::Relate("relate query"),
            ))
            .unwrap();
        registry.register(entry::<Second>("shell.show_x")).unwrap();
        let map = "| `relate query` | The query workspace |\n\n\
                   ## Actions that change only the app's view\n\n| `shell.show_x` | x |";
        assert!(missing_from_cli_map(registry.all(), map).is_empty());
        assert_eq!(
            missing_from_cli_map(registry.all(), "| `relate info` |"),
            ["query.run", "shell.show_x"]
        );
    }
}
