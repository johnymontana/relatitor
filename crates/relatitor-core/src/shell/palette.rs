//! How the command palette (issue #36) orders what it lists: plain data in, the
//! order out, with no window (ADR-0004).
//!
//! The app builds one [`PaletteCandidate`] for each thing the palette can pick:
//! an action from the action registry, an open database, a recent store, a label
//! of the database showing, a saved query. Nodes found by the palette's
//! search ([`PaletteKind::Node`], issue #53) are not ranked here: they come
//! from the search, best score first. [`rank`] keeps the candidates that
//! match what was typed and orders them:
//!
//! 1. the title starts with the query;
//! 2. a word of the title starts with it;
//! 3. the title holds it anywhere;
//! 4. only the detail holds it (a path, a statement, an action id).
//!
//! Case is ignored, and the query is trimmed. Candidates in the same tier keep the
//! order they were given in. Opening the palette lists every action, followed
//! by up to [`MAX_RESULTS`] other entries. Typed searches have one shared limit.

/// Maximum search results, or non-action entries when browsing.
pub const MAX_RESULTS: usize = 200;

/// What a candidate is. The palette shows it beside the title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaletteKind {
    /// An action from the action registry.
    Action,
    /// A database open in the window.
    Database,
    /// A store opened before.
    Recent,
    /// A label of the database showing.
    Label,
    /// A query saved for the database showing.
    SavedQuery,
    /// A node found by the palette's search (issue #53).
    Node,
}

impl PaletteKind {
    /// The word the palette shows for the kind, or nothing for an action.
    pub fn word(self) -> Option<&'static str> {
        match self {
            PaletteKind::Action => None,
            PaletteKind::Database => Some("Database"),
            PaletteKind::Recent => Some("Recent"),
            PaletteKind::Label => Some("Label"),
            PaletteKind::SavedQuery => Some("Saved query"),
            PaletteKind::Node => Some("Node"),
        }
    }
}

/// One thing the palette can list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteCandidate {
    pub kind: PaletteKind,
    /// What the row says, such as "Show the Query tab" or a database's name.
    pub title: String,
    /// More to match on, shown muted or not at all: a path, a statement, an
    /// action id.
    pub detail: String,
}

impl PaletteCandidate {
    pub fn new(kind: PaletteKind, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            kind,
            title: title.into(),
            detail: detail.into(),
        }
    }
}

/// The indices into `candidates` that match `query`, best first. See the module
/// documentation for the order.
pub fn rank(query: &str, candidates: &[PaletteCandidate]) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        // The registry can grow independently of the databases, recents,
        // labels and saved queries that follow it.
        let indices = 0..candidates.len();
        let actions = indices
            .clone()
            .filter(|&i| candidates[i].kind == PaletteKind::Action);
        let others = indices.filter(|&i| candidates[i].kind != PaletteKind::Action);
        return actions.chain(others.take(MAX_RESULTS)).collect();
    }
    let mut ranked: Vec<(u8, usize)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| Some((tier(&query, candidate)?, index)))
        .collect();
    // A stable sort: the same tier keeps the given order.
    ranked.sort_by_key(|(tier, _)| *tier);
    ranked
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, index)| index)
        .collect()
}

/// How well `candidate` matches `query` (lower case, not empty): 0 to 3 as the
/// module documentation numbers them less one, or None.
fn tier(query: &str, candidate: &PaletteCandidate) -> Option<u8> {
    let title = candidate.title.to_lowercase();
    let mut best = None;
    for (at, _) in title.match_indices(query) {
        let tier = if at == 0 {
            0
        } else if title[..at]
            .chars()
            .next_back()
            .is_some_and(|before| !before.is_alphanumeric())
        {
            1
        } else {
            2
        };
        best = Some(best.map_or(tier, |best: u8| best.min(tier)));
        if tier == 0 {
            break;
        }
    }
    best.or_else(|| candidate.detail.to_lowercase().contains(query).then_some(3))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(title: &str, detail: &str) -> PaletteCandidate {
        PaletteCandidate::new(PaletteKind::Action, title, detail)
    }

    fn titles<'a>(query: &str, candidates: &'a [PaletteCandidate]) -> Vec<&'a str> {
        rank(query, candidates)
            .into_iter()
            .map(|index| candidates[index].title.as_str())
            .collect()
    }

    #[test]
    fn prefixes_come_before_word_starts_before_the_rest() {
        let candidates = [
            action("Explain the statement", "query.explain"),
            action("Show the Schema tab", "shell.show_schema"),
            action("Schema of the store", "x.schema"),
            action("Subschematic", "x.sub"),
            action("Unrelated", "x.schema_detail"),
        ];
        assert_eq!(
            titles("sch", &candidates),
            [
                "Schema of the store",
                "Show the Schema tab",
                "Subschematic",
                "Unrelated"
            ]
        );
    }

    #[test]
    fn case_and_surrounding_space_are_ignored() {
        let candidates = [action("Show the Query tab", "shell.show_query")];
        for query in ["query", "QUERY", "  Query Tab "] {
            assert_eq!(
                titles(query, &candidates),
                ["Show the Query tab"],
                "{query}"
            );
        }
        assert!(titles("no such thing", &candidates).is_empty());
    }

    #[test]
    fn the_same_tier_keeps_the_given_order() {
        let candidates = [
            action("Run b", ""),
            action("Run a", ""),
            PaletteCandidate::new(PaletteKind::Database, "Run c", ""),
        ];
        assert_eq!(titles("run", &candidates), ["Run b", "Run a", "Run c"]);
    }

    #[test]
    fn a_detail_matches_after_every_title() {
        let candidates = [
            PaletteCandidate::new(PaletteKind::Recent, "movies", "/stores/graphs/movies.rl"),
            action("Show graphs", ""),
        ];
        assert_eq!(titles("graphs", &candidates), ["Show graphs", "movies"]);
    }

    #[test]
    fn an_empty_query_lists_everything_actions_first() {
        let candidates = [
            PaletteCandidate::new(PaletteKind::Database, "movies", ""),
            action("Show the Query tab", ""),
            PaletteCandidate::new(PaletteKind::Label, "Person", ""),
            action("Run the statement", ""),
        ];
        assert_eq!(
            titles("   ", &candidates),
            [
                "Show the Query tab",
                "Run the statement",
                "movies",
                "Person"
            ]
        );
    }

    #[test]
    fn typed_searches_return_at_most_max_results() {
        let candidates: Vec<_> = (0..MAX_RESULTS + 50)
            .map(|n| action(&format!("Item {n}"), ""))
            .collect();
        assert_eq!(rank("item", &candidates).len(), MAX_RESULTS);
        assert_eq!(rank("item", &candidates)[0], 0);
    }

    #[test]
    fn browsing_keeps_every_action_and_bounds_other_entries_separately() {
        let count = MAX_RESULTS + 1;
        let candidates: Vec<_> = (0..count)
            .flat_map(|_| {
                [
                    PaletteCandidate::new(PaletteKind::Database, "Item", ""),
                    action("Item", ""),
                ]
            })
            .collect();
        let expected: Vec<_> = (0..count)
            .map(|i| 2 * i + 1)
            .chain((0..MAX_RESULTS).map(|i| 2 * i))
            .collect();
        assert_eq!(rank("", &candidates), expected);
        assert_eq!(rank("  ", &candidates), expected);
        assert_eq!(
            rank("item", &candidates),
            (0..MAX_RESULTS).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_word_start_after_punctuation_counts() {
        let candidates = [action("Open a database…", ""), action("x-ray", "")];
        assert_eq!(titles("ray", &candidates), ["x-ray"]);
        assert_eq!(titles("data", &candidates), ["Open a database…"]);
    }

    #[test]
    fn every_kind_but_an_action_has_a_word() {
        assert_eq!(PaletteKind::Action.word(), None);
        for kind in [
            PaletteKind::Database,
            PaletteKind::Recent,
            PaletteKind::Label,
            PaletteKind::SavedQuery,
            PaletteKind::Node,
        ] {
            assert!(kind.word().is_some());
        }
    }
}
