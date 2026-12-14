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

use std::sync::Arc;

use super::app::AppSettings;
use super::database::{DatabasePreferences, SavedQuery};
use super::writer::{DatabaseChange, LibraryChange};
use crate::query::library::{MAX_LIBRARY_QUERIES, TransferError};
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
        default_guardrails,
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
        default_guardrails: pick(
            &stored.default_guardrails,
            &base.default_guardrails,
            default_guardrails,
        ),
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

impl DatabaseChange {
    /// Reconstruct the list before optimistic source removals. Indices
    /// are relative to preceding moves, so undo them in reverse order.
    fn restore_sources(&self, prefs: &mut DatabasePreferences) {
        for moved in self.moved.iter().rev() {
            let list = &mut prefs.saved_queries;
            if find(list, &moved.query.name).is_none() {
                list.insert(moved.at.min(list.len()), moved.query.clone());
            }
        }
    }

    fn remove_delivered(&self, prefs: &mut DatabasePreferences) {
        for moved in &self.moved {
            if moved.delivered {
                // The same name may now refer to a different statement.
                prefs.saved_queries.retain(|q| q != &moved.query);
            }
        }
    }

    /// Restore the rejected sources in a cached or pending copy, keeping
    /// their order even if a later move of an earlier row succeeded.
    pub fn reconcile_moves(&self, prefs: &mut DatabasePreferences) {
        self.restore_sources(prefs);
        self.remove_delivered(prefs);
    }

    /// A restored source can shift the indices of later moves. Undo
    /// those moves first, restore the earlier sources in both copies,
    /// then replay the later moves at their corrected positions.
    pub fn rebase_moves(&mut self, earlier: &Self) {
        if let Some(base) = &mut self.base {
            earlier.reconcile_moves(base);
        }
        let mut new = std::mem::take(&mut self.new);
        self.restore_sources(&mut new);
        earlier.reconcile_moves(&mut new);
        for moved in &mut self.moved {
            if let Some(at) = new.saved_queries.iter().position(|q| q == &moved.query) {
                moved.at = at;
                new.saved_queries.remove(at);
            }
        }
        self.new = new;
    }
}

/// Merge ordinary preference edits first. A move removes its source only
/// when its exact destination survived both coalescing and the Library
/// merge under the writer lease.
pub(super) fn merge_database_change(
    stored: Option<&DatabasePreferences>,
    change: &mut DatabaseChange,
    library: Option<&[&SavedQuery]>,
) -> DatabasePreferences {
    let mut new = std::mem::take(&mut change.new);
    change.restore_sources(&mut new);
    let mut prefs = match (stored, &change.base) {
        (Some(stored), Some(base)) => merge_database(stored, base, &new),
        _ => new,
    };
    for moved in &mut change.moved {
        moved.delivered = library.is_some_and(|rows| rows.contains(&&moved.query));
    }
    change.remove_delivered(&mut prefs);
    prefs
}

/// One database's preferences to write: the fields this handle changed from
/// `base` to `new`, and the others as `stored` holds them.
fn merge_database(
    stored: &DatabasePreferences,
    base: &DatabasePreferences,
    new: &DatabasePreferences,
) -> DatabasePreferences {
    // Exhaustive, so that a field added later cannot be left out of the merge.
    let DatabasePreferences {
        label_colours,
        graph_style,
        saved_queries,
        lenses,
        ai_data,
        embedding_model,
        document_mapping,
    } = new;
    DatabasePreferences {
        label_colours: pick(&stored.label_colours, &base.label_colours, label_colours),
        graph_style: pick(&stored.graph_style, &base.graph_style, graph_style),
        saved_queries: pick(&stored.saved_queries, &base.saved_queries, saved_queries),
        lenses: pick(&stored.lenses, &base.lenses, lenses),
        ai_data: pick(&stored.ai_data, &base.ai_data, ai_data),
        embedding_model: pick(
            &stored.embedding_model,
            &base.embedding_model,
            embedding_model,
        ),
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
) -> Result<Vec<&'a SavedQuery>, TransferError> {
    let merged = if stored == base {
        // Preserve the exact order, including a rename in place.
        new.iter().collect()
    } else {
        merge_by_name(stored, base, new)
    };
    // Two handles can each fit their additions but together exceed the
    // read limit. Reject the edit without truncating either handle's list.
    if merged.len() > MAX_LIBRARY_QUERIES {
        return Err(TransferError::LibraryFull);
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
    const APP_EDITS: [(&str, AppEdit); 8] = [
        ("theme", |a| a.theme = ThemeChoice::Light),
        ("recents", |a| a.push_recent("/data/a.rl")),
        ("watched_folders", |a| {
            a.watch_folder("/data");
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
    const DATABASE_EDITS: [(&str, DatabaseEdit); 7] = [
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
        ("lenses", |p| {
            p.lenses.last_lens = Some(Lens::Map);
            p.lenses.map_point = Some(PropertyRef {
                label: "Place".into(),
                property: "at".into(),
            });
        }),
        ("ai_data", |p| p.ai_data.result_rows = true),
        ("embedding_model", |p| p.embedding_model = Some("e".into())),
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
