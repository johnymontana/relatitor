//! Three-way merges for saves (issue #245).
//!
//! Each [`SettingsStore`](super::SettingsStore) handle keeps its own copy of
//! the settings. Another handle on the same folder, a second window's or a
//! second running copy of the app's, may save between this handle's load and
//! its save. A save therefore writes only the fields its handle changed: the
//! writer thread reads what the store holds under the writer lease, and for
//! each field takes this handle's value when it differs from the value the
//! handle started from (the base), and the stored value otherwise.
//!
//! The merge is by field. A field that both handles changed takes the value
//! saved last, whole: the recents, each database's saved queries and the
//! label colours are each one field. The Library merges by query (issue #386).

use std::fmt;
use std::sync::Arc;

use super::app::AppSettings;
use super::database::{AiDataSwitches, DatabasePreferences, SavedQuery};
use crate::query::library::MAX_LIBRARY_QUERIES;
use crate::query::saved::find;

/// `new` where it differs from `base`, else `stored`.
fn pick<T: PartialEq + Clone>(stored: &T, base: &T, new: &T) -> T {
    if new != base {
        new.clone()
    } else {
        stored.clone()
    }
}

/// The app settings to write: the fields this handle changed from `base` to
/// `new`, and the others as `stored` holds them.
pub(super) fn merge_app(
    stored: &AppSettings,
    base: &AppSettings,
    new: &AppSettings,
) -> AppSettings {
    // Exhaustive, so that a field added later cannot be left out of the merge.
    let AppSettings {
        theme,
        recents,
        watched_folders,
        connections,
        default_guardrails,
        default_limits,
        model,
        shell,
        history_stores_values,
        saved_query_keeps_values,
    } = new;
    AppSettings {
        theme: pick(&stored.theme, &base.theme, theme),
        recents: pick(&stored.recents, &base.recents, recents),
        watched_folders: pick(
            &stored.watched_folders,
            &base.watched_folders,
            watched_folders,
        ),
        connections: {
            // Profiles are immutable once added. Only remove ids that this
            // handle observed. Concurrent additions from other windows survive.
            let mut result = stored.connections.clone();
            result.retain(|c| !base.connections.contains(c) || connections.contains(c));
            result.extend(
                connections
                    .iter()
                    .filter(|c| !base.connections.contains(c) && !stored.connections.contains(c))
                    .cloned(),
            );
            result
        },
        default_guardrails: pick(
            &stored.default_guardrails,
            &base.default_guardrails,
            default_guardrails,
        ),
        default_limits: pick(&stored.default_limits, &base.default_limits, default_limits),
        model: pick(&stored.model, &base.model, model),
        shell: pick(&stored.shell, &base.shell, shell),
        history_stores_values: pick(
            &stored.history_stores_values,
            &base.history_stores_values,
            history_stores_values,
        ),
        saved_query_keeps_values: pick(
            &stored.saved_query_keeps_values,
            &base.saved_query_keeps_values,
            saved_query_keeps_values,
        ),
    }
}

/// Changes relative to the last snapshot read by this handle. Pending
/// transfers do not alter either snapshot.
#[derive(Debug)]
pub(super) struct DatabaseChange {
    pub base: Option<DatabasePreferences>,
    pub new: DatabasePreferences,
}

impl DatabaseChange {
    /// Preserve later field edits over the source snapshot the writer committed.
    pub fn rebase(&mut self, committed: &DatabasePreferences) {
        if let Some(base) = &self.base {
            self.new = merge_database(committed, base, &self.new);
        }
        self.base = Some(committed.clone());
    }
}

#[derive(Debug)]
pub(super) struct LibraryChange {
    pub base: Arc<[SavedQuery]>,
    pub new: Arc<[SavedQuery]>,
}

/// Conflicts discovered under the settings writer lease, after validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryConflict {
    Capacity,
    DestinationMissing,
}

impl fmt::Display for LibraryConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Capacity => write!(
                f,
                "The library holds at most {MAX_LIBRARY_QUERIES} queries. Delete one first."
            ),
            Self::DestinationMissing => {
                f.write_str("The library entry was changed or removed. The saved query was kept.")
            }
        }
    }
}

/// A validated move owns both rows. The destination name may be trimmed.
/// Neither a later reorder nor a new statement with the same name can
/// redirect a move to a different saved query.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryMove {
    pub(crate) source: SavedQuery,
    pub(crate) destination: SavedQuery,
}

impl LibraryMove {
    /// Apply the source half after delivery, also used for in-memory lists.
    pub fn remove_source(self, prefs: &mut DatabasePreferences) {
        prefs.saved_queries.retain(|q| q != &self.source);
    }

    pub(super) fn apply(
        self,
        library: Result<&[&SavedQuery], &LibraryConflict>,
        prefs: &mut DatabasePreferences,
    ) -> Result<(), LibraryConflict> {
        let rows = library.map_err(|error| *error)?;
        if !rows.contains(&&self.destination) {
            return Err(LibraryConflict::DestinationMissing);
        }
        self.remove_source(prefs);
        Ok(())
    }
}

/// One database's preferences to write: the fields this handle changed from
/// `base` to `new`, and the others as `stored` holds them.
pub(super) fn merge_database(
    stored: &DatabasePreferences,
    base: &DatabasePreferences,
    new: &DatabasePreferences,
) -> DatabasePreferences {
    // Exhaustive, so that a field added later cannot be left out of the merge.
    let DatabasePreferences {
        label_colours,
        graph_style,
        saved_queries,
        remote_images,
        dismissed_findings,
        lenses,
        ai_data,
        embedding_model,
        document_mapping,
        place_dots,
    } = new;
    DatabasePreferences {
        label_colours: pick(&stored.label_colours, &base.label_colours, label_colours),
        graph_style: pick(&stored.graph_style, &base.graph_style, graph_style),
        saved_queries: pick(&stored.saved_queries, &base.saved_queries, saved_queries),
        remote_images: pick(&stored.remote_images, &base.remote_images, remote_images),
        dismissed_findings: stored
            .dismissed_findings
            .difference(&base.dismissed_findings)
            .chain(dismissed_findings.difference(&base.dismissed_findings))
            .chain(dismissed_findings.intersection(&stored.dismissed_findings))
            .cloned()
            .collect(),
        lenses: pick(&stored.lenses, &base.lenses, lenses),
        // Each disclosure has its own switch. Saving one from a stale
        // view must never restore a permission revoked in another.
        ai_data: AiDataSwitches {
            sample_values: pick(
                &stored.ai_data.sample_values,
                &base.ai_data.sample_values,
                &ai_data.sample_values,
            ),
            result_rows: pick(
                &stored.ai_data.result_rows,
                &base.ai_data.result_rows,
                &ai_data.result_rows,
            ),
        },
        embedding_model: pick(
            &stored.embedding_model,
            &base.embedding_model,
            embedding_model,
        ),
        place_dots: {
            let mut dots = stored.place_dots.clone();
            for id in base.place_dots.difference(place_dots) {
                dots.remove(id);
            }
            dots.extend(place_dots.difference(&base.place_dots).cloned());
            dots
        },
        document_mapping: pick(
            &stored.document_mapping,
            &base.document_mapping,
            document_mapping,
        ),
    }
}

/// Apply only this handle's edits, matching names as Save and Rename do.
/// A name missing from both copies belongs to another handle. A name
/// unchanged in both stays deleted if another handle removed it.
pub(super) fn merge_library<'a>(
    stored: &'a [SavedQuery],
    base: &[SavedQuery],
    new: &'a [SavedQuery],
) -> Result<Vec<&'a SavedQuery>, LibraryConflict> {
    let merged = if stored == base {
        // Preserve the exact order, including a rename in place.
        new.iter().collect()
    } else {
        merge_by_name(stored, base, new)
    };
    // Two handles can each fit their additions but together exceed the
    // read limit. Reject the edit without truncating either handle's list.
    if merged.len() > MAX_LIBRARY_QUERIES {
        return Err(LibraryConflict::Capacity);
    }
    Ok(merged)
}

impl LibraryChange {
    /// A later snapshot was edited on top of a refused save. Replay only
    /// the later changes against the handle's last accepted copy. The
    /// writer checks capacity against the actual store on the next save.
    pub fn rebase(&mut self, accepted: Arc<[SavedQuery]>) {
        self.new = merge_by_name(&accepted, &self.base, &self.new)
            .into_iter()
            .cloned()
            .collect();
        self.base = accepted;
    }
}

fn merge_by_name<'a>(
    stored: &'a [SavedQuery],
    base: &[SavedQuery],
    new: &'a [SavedQuery],
) -> Vec<&'a SavedQuery> {
    let mut merged = Vec::new();
    for query in stored {
        let before = find(base, &query.name).map(|i| &base[i]);
        let after = find(new, &query.name).map(|i| &new[i]);
        if before == after {
            merged.push(query);
        } else if let Some(changed) = after {
            merged.push(changed);
        }
    }
    for query in new {
        if find(stored, &query.name).is_none()
            && find(base, &query.name).is_none_or(|i| base[i] != *query)
        {
            merged.push(query);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{
        ColourSlot, DocumentMapping, Lens, ModelChoice, ModelProvider, PropertyRef, SavedQuery,
        ThemeChoice,
    };
    use crate::shell::{Rect, WindowPlacement};

    #[test]
    fn library_names_ignore_case_and_the_last_edit_to_a_query_wins() {
        let old = crate::query::saved::new_saved_query(
            "People".into(),
            "RETURN 1".into(),
            &crate::session::Params::new(),
            true,
        );
        let mut other = old.clone();
        other.name = "PEOPLE".into();
        let mut mine = old.clone();
        mine.description = "New description".into();
        let base = [old];
        let stored = [other];
        let new = [mine];
        assert_eq!(merge_library(&stored, &base, &base).unwrap(), [&stored[0]]);
        assert_eq!(merge_library(&stored, &base, &new).unwrap(), [&new[0]]);
    }

    /// Changes one field of the app settings.
    type AppEdit = fn(&mut AppSettings);

    /// One edit per field, each to a value other than the default.
    const APP_EDITS: [(&str, AppEdit); 10] = [
        ("theme", |a| a.theme = ThemeChoice::Light),
        ("recents", |a| a.push_recent("/data/a.rl")),
        ("watched_folders", |a| {
            a.watch_folder("/data");
        }),
        ("connections", |a| {
            a.connections.push(crate::operate::sync::Connection {
                id: 3,
                name: "Example".into(),
                uri: "https://example.org".into(),
                username: "neo4j".into(),
                database: None,
                plain: false,
                saved: false,
            });
        }),
        ("default_limits", |a| {
            a.default_limits.traversal_depth = Some(16)
        }),
        ("default_guardrails", |a| a.default_guardrails.row_limit = 9),
        ("model", |a| {
            a.model = Some(ModelChoice {
                provider: ModelProvider::Anthropic,
                model: "m".into(),
            })
        }),
        ("shell", |a| {
            a.shell.window = Some(WindowPlacement {
                bounds: Rect::new(1., 2., 300., 400.),
                maximized: false,
            })
        }),
        ("history_stores_values", |a| {
            a.history_stores_values = !a.history_stores_values
        }),
        ("saved_query_keeps_values", |a| {
            a.saved_query_keeps_values = !a.saved_query_keeps_values
        }),
    ];

    #[test]
    fn each_app_field_this_handle_changed_is_written() {
        let base = AppSettings::default();
        for (name, edit) in APP_EDITS {
            let mut new = base.clone();
            edit(&mut new);
            assert_eq!(merge_app(&base, &base, &new), new, "{name}");
        }
    }

    #[test]
    fn each_app_field_another_handle_saved_is_kept() {
        let base = AppSettings::default();
        for (name, edit) in APP_EDITS {
            let mut stored = base.clone();
            edit(&mut stored);
            // This handle changed every other field.
            let mut new = base.clone();
            for (other, other_edit) in APP_EDITS {
                if other != name {
                    other_edit(&mut new);
                }
            }
            let merged = merge_app(&stored, &base, &new);
            let mut expected = new.clone();
            edit(&mut expected);
            assert_eq!(merged, expected, "{name}");
        }
    }

    #[test]
    fn an_app_field_both_changed_takes_this_handles_value() {
        let base = AppSettings::default();
        let stored = AppSettings {
            theme: ThemeChoice::Light,
            ..base.clone()
        };
        let new = AppSettings {
            theme: ThemeChoice::Dark,
            ..base.clone()
        };
        assert_eq!(merge_app(&stored, &base, &new).theme, ThemeChoice::Dark);
    }

    #[test]
    fn an_unchanged_save_writes_what_is_stored() {
        let base = AppSettings::default();
        let mut stored = base.clone();
        for (_, edit) in APP_EDITS {
            edit(&mut stored);
        }
        assert_eq!(merge_app(&stored, &base, &base), stored);
    }

    /// Changes one field of a database's preferences.
    type DatabaseEdit = fn(&mut DatabasePreferences);

    /// One edit per field, each to a value other than the default.
    const DATABASE_EDITS: [(&str, DatabaseEdit); 11] = [
        ("label_colours", |p| {
            p.label_colours
                .assign("Person", ColourSlot::new(1).unwrap())
        }),
        ("graph_style", |p| {
            p.graph_style
                .labels
                .entry("Person".into())
                .or_default()
                .caption = Some("name".into())
        }),
        ("saved_queries", |p| {
            p.saved_queries.push(SavedQuery {
                name: "q".into(),
                description: String::new(),
                statement: "RETURN 1".into(),
                parameters: Vec::new(),
                keeps_values: true,
                parameter_names: Vec::new(),
            })
        }),
        ("remote_images", |p| p.remote_images = true),
        ("dismissed_findings", |p| {
            p.dismissed_findings.insert("rule".into());
        }),
        ("lenses", |p| {
            p.lenses.last_lens = Some(Lens::Map);
            p.lenses.map_point = Some(PropertyRef {
                label: "Place".into(),
                property: "at".into(),
            });
        }),
        ("sample_values", |p| p.ai_data.sample_values = true),
        ("result_rows", |p| p.ai_data.result_rows = true),
        ("embedding_model", |p| p.embedding_model = Some("e".into())),
        ("place_dots", |p| {
            p.place_dots.insert("8".into());
        }),
        ("document_mapping", |p| {
            p.document_mapping = Some(DocumentMapping {
                document_label: "Document".into(),
                chunk_label: "Chunk".into(),
                chunk_to_document: "PART_OF".into(),
                next_chunk: "NEXT".into(),
                chunk_to_entity: "MENTIONS".into(),
            })
        }),
    ];

    #[test]
    fn each_database_field_this_handle_changed_is_written() {
        let base = DatabasePreferences::default();
        for (name, edit) in DATABASE_EDITS {
            let mut new = base.clone();
            edit(&mut new);
            assert_eq!(merge_database(&base, &base, &new), new, "{name}");
        }
    }

    #[test]
    fn each_database_field_another_handle_saved_is_kept() {
        let base = DatabasePreferences::default();
        for (name, edit) in DATABASE_EDITS {
            let mut stored = base.clone();
            edit(&mut stored);
            let mut new = base.clone();
            for (other, other_edit) in DATABASE_EDITS {
                if other != name {
                    other_edit(&mut new);
                }
            }
            let merged = merge_database(&stored, &base, &new);
            let mut expected = new.clone();
            edit(&mut expected);
            assert_eq!(merged, expected, "{name}");
        }
    }

    #[test]
    fn saved_queries_both_changed_take_this_handles_list() {
        let base = DatabasePreferences::default();
        let mut stored = base.clone();
        (DATABASE_EDITS[2].1)(&mut stored);
        let mut new = base.clone();
        new.saved_queries.push(SavedQuery {
            name: "mine".into(),
            description: String::new(),
            statement: "RETURN 2".into(),
            parameters: Vec::new(),
            keeps_values: true,
            parameter_names: Vec::new(),
        });
        assert_eq!(
            merge_database(&stored, &base, &new).saved_queries,
            new.saved_queries
        );
    }
}
