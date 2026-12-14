//! Finding nodes and working with the selection in the inspector.

use super::{NO_DATABASE, Outcome, Shell, until, update};
use gpui::{AsyncWindowContext, WeakEntity};
use relatitor_core::shell::DatabaseTab;

pub(super) async fn search(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    text: &str,
) -> Outcome {
    let opened = update(this, cx, |shell, window, cx| {
        shell.open_palette(window, cx);
        shell
            .search
            .update(cx, |search, cx| search.set_text(text, cx));
        shell.palette_query_changed(cx);
        Ok(())
    });
    if !matches!(opened, Outcome::Done) {
        return opened;
    }
    let ended = until(this, cx, |shell, _, cx| {
        let nodes = shell.palette().node_search();
        nodes.is_settled(cx) && nodes.shown_for().is_some()
    })
    .await;
    if let Ok(Some(words)) = this.read_with(cx, |shell, _| {
        shell.palette().node_search().outcome().map(|outcome| {
            if outcome.fallback {
                format!("fallback, {} hits", outcome.hits.len())
            } else {
                format!(
                    "{} hits in {} labels",
                    outcome.hits.len(),
                    outcome.label_count()
                )
            }
        })
    }) {
        eprintln!("relatitor: start: search: {words}");
    }
    ended.into()
}

pub(super) async fn similar(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    // The button is on once the catalog has its indexes.
    let mut sent = None;
    let ready = until(this, cx, |shell, _, cx| {
        let Some(id) = shell.open_showing() else {
            return true;
        };
        shell.find_similar_selected(cx);
        let started = shell.similar.get(id).is_some();
        if started {
            sent = Some(id);
        }
        started
    })
    .await;
    let Some(id) = sent else {
        return if ready {
            Outcome::Skipped(NO_DATABASE)
        } else {
            Outcome::Skipped("no node with a vector index is selected")
        };
    };
    until(this, cx, |shell, _, cx| {
        shell.similar.get(id).is_none_or(|state| !state.is_busy(cx))
    })
    .await
    .into()
}

pub(super) fn inspector_open_query(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
) -> Outcome {
    let mut words = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.inspector_open_in_query(cx);
        let tab = shell
            .query
            .get(id)
            .ok_or("the inspector shows no node or relationship")?;
        let params: Vec<String> = tab
            .params
            .to_rows(cx)
            .into_iter()
            .map(|row| format!("${} = {}", row.name, row.text))
            .collect();
        words = Some(format!(
            "{} ({})",
            tab.editor.read(cx).text(),
            params.join(", ")
        ));
        Ok(())
    });
    if let Some(words) = words {
        eprintln!("relatitor: start: open in query: {words}");
    }
    outcome
}

/// The word `search-hit:<n>`: chooses the n-th node hit, in the order the
/// palette lists them, of the last `search:`, as Enter does, then waits
/// until the Explore tab's Graph lens has read for it and prints where the
/// node is.
pub(super) async fn search_hit(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    n: usize,
) -> Outcome {
    let mut chosen = None;
    let outcome = update(this, cx, |shell, window, cx| {
        let nodes = shell.palette().node_search();
        let db = nodes
            .shown_db()
            .ok_or("no search has ended: use search: first")?;
        let hit = nodes
            .rows()
            .iter()
            .filter_map(|row| match row {
                crate::shell::palette::NodeRow::Hit { hit } => nodes.hit(*hit),
                _ => None,
            })
            .nth(n)
            .ok_or("the search has fewer hits")?;
        let (node, label, caption) = (hit.element_id(), hit.label.clone(), hit.caption.clone());
        shell.close_palette(window, cx);
        shell.open_search_hit(db, &node, &label, cx);
        chosen = Some((db, node, label, caption));
        Ok(())
    });
    let Some((db, node, label, caption)) = chosen else {
        return outcome;
    };
    let shown = until(this, cx, |shell, _, cx| {
        shell.explore_lens_settled(db, cx)
            && shell
                .route
                .workspace()
                .get(db)
                .and_then(|d| d.graph(DatabaseTab::Explore))
                .is_some_and(|m| m.nodes().iter().any(|n| n.id == node))
    })
    .await;
    if !shown {
        return Outcome::TimedOut;
    }
    if let Ok((added, focused)) = this.read_with(cx, |shell, _| {
        (
            shell.explore_graph_added(db),
            shell.explore_graph_focus_requested(db) == Some(node.as_str()),
        )
    }) {
        let place = if added { "added" } else { "in sample" };
        // The lens asked the surface to bring the node into view (issue #436).
        let focused = if focused { ", focused" } else { "" };
        eprintln!(
            "relatitor: start: search hit: {label} {caption} on the Graph lens ({place}{focused})"
        );
    }
    Outcome::Done
}
