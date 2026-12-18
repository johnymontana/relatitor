//! The query history and pinned results (issue #29): what the history keeps of
//! a statement that ended, how it is searched and summed up, and how many
//! results can be pinned.
//!
//! The history is kept per database in the settings store
//! ([`SettingsStore::record_history`](crate::settings::SettingsStore::record_history)),
//! capped at [`MAX_HISTORY_PER_DATABASE`](crate::settings::MAX_HISTORY_PER_DATABASE)
//! entries. A parameter's name is always kept; its value only when the app
//! setting `history_stores_values` is on, which it is not by default: a value
//! can be a secret.

use std::path::Path;
use std::time::SystemTime;

use super::{QueryFailure, QueryResult, took_text};
use crate::result::{Value, group_thousands};
use crate::session::{Params, SessionError};
use crate::settings::{HistoryEntry, HistoryOutcome, SavedParameter, StoreIdentity};
use crate::shell::DatabaseRef;

/// How many results can be pinned at once in one database's Query tab. A
/// pinned result is a whole `ResultSet` in memory, with no row limit from the
/// engine, so the number is capped. Pinning one more when the cap
/// is reached closes the oldest pin first (issue #280): see [`pins_to_drop`].
pub const MAX_PINS: usize = 5;

/// How many of the oldest pins are closed before one more is pinned, when
/// `pinned` are pinned now, so that at most [`MAX_PINS`] remain after it.
pub fn pins_to_drop(pinned: usize) -> usize {
    (pinned + 1).saturating_sub(MAX_PINS)
}

/// The identity a database's history and preferences are kept under: its
/// canonical path, and no id.
///
/// No store reports an id with Relate 1.6.0 (issue #224): the cold metadata
/// of a directory store and of a `.rl` bundle (`relate_storage::StoreInfo`,
/// its `Manifest`, and `relate info --json`) holds the layout, the codec, the
/// checkpoint, sizes, counts and the catalog, but nothing that names the store
/// itself. So the id is `None` and the key is the path's, as it always was.
/// When an engine reports one, pass it to [`store_identity_with`]: the id then
/// becomes the key, and data saved under the path alone is still found
/// ([`StoreIdentity::path_only`]).
///
/// It reads nothing from disk but the path's canonical form, as it is called
/// while drawing.
pub fn store_identity(database: &DatabaseRef) -> StoreIdentity {
    if let Some(port) = database.served_port() {
        // The port can serve a different database. Keep saved queries,
        // history and preferences separate from the locked local store.
        // Do not canonicalize the address or let a store id fall back
        // to the local path during settings migration.
        let local = StoreIdentity::new(database.path(), None).key();
        return StoreIdentity::new(format!("http://127.0.0.1:{port}/db/neo4j/{local}"), None);
    }
    store_identity_with(database.path(), None)
}

/// The identity of the store at `path` that reports `reported_id`: the
/// canonical path (as [`StoreIdentity::from_path`] gives it), and the id with
/// surrounding white space taken off. An empty id is no id.
pub fn store_identity_with(path: &Path, reported_id: Option<&str>) -> StoreIdentity {
    let id = reported_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    StoreIdentity::from_path(path, id)
}

/// The history entry for a statement that ended now, at `now`. Its start is
/// `now` less the time it took. The names of its parameters are always kept;
/// their values only when `keep_values` is on. When values are not kept, a
/// text value is also taken out of a failure's message, in case the engine
/// repeated it there.
pub fn entry_for(
    outcome: Result<&QueryResult, &QueryFailure>,
    now: SystemTime,
    keep_values: bool,
) -> HistoryEntry {
    let (request, took) = match outcome {
        Ok(result) => (&result.request, result.took),
        Err(failure) => (&failure.request, failure.took),
    };
    let rows = match outcome {
        Ok(result) => result.output.rows().map(|rows| rows.kept_rows),
        Err(_) => None,
    };
    let outcome = match outcome {
        Ok(_) => HistoryOutcome::Succeeded,
        Err(failure) => match &failure.error {
            SessionError::Cancelled => HistoryOutcome::Cancelled,
            SessionError::TimedOut { .. } => HistoryOutcome::TimedOut,
            error => {
                let mut message = error.to_string();
                if !keep_values {
                    message = redact(&message, &request.params);
                }
                HistoryOutcome::Failed { message }
            }
        },
    };
    HistoryEntry {
        statement: request.statement.clone(),
        at: now.checked_sub(took).unwrap_or(now),
        duration: took,
        rows,
        outcome,
        parameter_names: request.params.keys().cloned().collect(),
        parameter_values: keep_values.then(|| {
            request
                .params
                .iter()
                .map(|(name, value)| SavedParameter {
                    name: name.clone(),
                    value: value.clone(),
                })
                .collect()
        }),
    }
}

/// What is put in place of a parameter's value taken out of a message.
const REDACTED: &str = "…";

/// `message` with every text parameter value of at least two characters taken
/// out.
fn redact(message: &str, params: &Params) -> String {
    let mut values: Vec<&str> = params
        .values()
        .filter_map(|value| match value {
            Value::String(text) if text.chars().count() >= 2 => Some(text.as_str()),
            _ => None,
        })
        .collect();
    // The longest first, so a value inside another is not left half done.
    values.sort_by_key(|text| std::cmp::Reverse(text.len()));
    values
        .into_iter()
        .fold(message.to_owned(), |message, text| {
            message.replace(text, REDACTED)
        })
}

/// The parameters an entry was run with, to load it back into the editor. A
/// name whose value was not kept has no value: the Params panel then shows it
/// empty for the user to fill in.
pub fn params_of(entry: &HistoryEntry) -> Params {
    entry
        .parameter_values
        .iter()
        .flatten()
        .map(|saved| (saved.name.clone(), saved.value.clone()))
        .collect()
}

/// Whether `entry` matches a search for `needle`: its statement, or one of its
/// parameter names, contains the needle, case ignored. An empty or blank
/// needle matches every entry.
pub fn matches(entry: &HistoryEntry, needle: &str) -> bool {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    entry.statement.to_lowercase().contains(&needle)
        || entry
            .parameter_names
            .iter()
            .any(|name| name.to_lowercase().contains(&needle))
}

/// The positions in `entries` of those that match `needle`, in order.
pub fn filter(entries: &[HistoryEntry], needle: &str) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches(entry, needle))
        .map(|(at, _)| at)
        .collect()
}

/// How an entry ended, in a word: `Succeeded`, `Failed`, `Stopped`,
/// `Timed out`.
pub fn outcome_word(outcome: &HistoryOutcome) -> &'static str {
    match outcome {
        HistoryOutcome::Succeeded => "Succeeded",
        HistoryOutcome::Failed { .. } => "Failed",
        HistoryOutcome::Cancelled => "Stopped",
        HistoryOutcome::TimedOut => "Timed out",
    }
}

/// The words under an entry in the history list: `41 ms · 12 rows` for one
/// that finished, `41 ms` for one with no rows (an Explain), and otherwise how
/// it ended, after the time it ran: `2.0 s · Failed`.
pub fn entry_words(entry: &HistoryEntry) -> String {
    let took = took_text(entry.duration);
    match (&entry.outcome, entry.rows) {
        (HistoryOutcome::Succeeded, Some(rows)) => {
            let n = usize::try_from(rows).unwrap_or(usize::MAX);
            let noun = if rows == 1 { "row" } else { "rows" };
            format!("{took} · {} {noun}", group_thousands(n))
        }
        (HistoryOutcome::Succeeded, None) => took,
        (outcome, _) => format!("{took} · {}", outcome_word(outcome)),
    }
}

/// The first line of a statement, trimmed, for a one-line list row. A
/// statement of more lines ends in `…`.
pub fn first_line(statement: &str) -> String {
    let mut lines = statement.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default().to_owned();
    if lines.next().is_some() {
        format!("{first} …")
    } else {
        first
    }
}

/// A clock time in the local time zone as `14:02`, for the history list and
/// the pinned tabs.
pub fn clock_text(at: SystemTime) -> String {
    let offset = chrono::DateTime::<chrono::Local>::from(at)
        .offset()
        .local_minus_utc();
    clock_text_at(at, i64::from(offset))
}

/// A clock time as `14:02` in a zone `offset` seconds east of UTC.
fn clock_text_at(at: SystemTime, offset: i64) -> String {
    let minutes = local_seconds(at, offset).div_euclid(60).rem_euclid(24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// Seconds since the epoch in a zone `offset` seconds east of UTC.
fn local_seconds(at: SystemTime, offset: i64) -> i64 {
    let secs = match at.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_secs()).unwrap_or(i64::MAX),
    };
    secs.saturating_add(offset)
}

/// When a history entry ran, in the local time zone: `14:02` on the day of
/// `now`, otherwise with its date, `11 Dec 14:02`.
pub fn when_text(at: SystemTime, now: SystemTime) -> String {
    let offset = |t| {
        i64::from(
            chrono::DateTime::<chrono::Local>::from(t)
                .offset()
                .local_minus_utc(),
        )
    };
    when_text_at(at, offset(at), now, offset(now))
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn when_text_at(at: SystemTime, at_offset: i64, now: SystemTime, now_offset: i64) -> String {
    let day = |t, offset| local_seconds(t, offset).div_euclid(86_400);
    let clock = clock_text_at(at, at_offset);
    if day(at, at_offset) == day(now, now_offset) {
        return clock;
    }
    match chrono::DateTime::from_timestamp(local_seconds(at, at_offset), 0) {
        Some(date) => {
            use chrono::Datelike as _;
            let month = MONTHS[date.month0() as usize];
            format!("{} {month} {clock}", date.day())
        }
        None => clock,
    }
}

/// The history as loaded from the store, with the entries recorded in this
/// run while it loaded in front, newest first. The store's read may already
/// hold some of them: an entry is the same when its statement and its start,
/// to the millisecond the store keeps, are.
pub fn merge_loaded(loaded: Vec<HistoryEntry>, recorded: &[HistoryEntry]) -> Vec<HistoryEntry> {
    let millis = |t: SystemTime| {
        t.duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
    };
    let same = |a: &HistoryEntry, b: &HistoryEntry| {
        a.statement == b.statement && millis(a.at) == millis(b.at)
    };
    let mut merged: Vec<HistoryEntry> = recorded
        .iter()
        .filter(|entry| !loaded.iter().any(|old| same(old, entry)))
        .cloned()
        .collect();
    merged.extend(loaded);
    merged.truncate(crate::settings::MAX_HISTORY_PER_DATABASE);
    merged
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::query::{QueryOutput, QueryRequest, RunKind};
    use crate::result::{QueryKind, ResultSet, Timings};
    use crate::session::{Explained, Rejection, RunOptions};

    #[test]
    fn pins_to_drop_makes_room_for_one_more() {
        for pinned in 0..MAX_PINS {
            assert_eq!(pins_to_drop(pinned), 0, "{pinned} pinned");
        }
        assert_eq!(pins_to_drop(MAX_PINS), 1);
        // More than the cap cannot happen, but would still end at the cap.
        assert_eq!(pins_to_drop(MAX_PINS + 2), 3);
        for pinned in 0..=MAX_PINS + 2 {
            assert!(pinned - pins_to_drop(pinned) < MAX_PINS, "{pinned} pinned");
        }
    }

    fn request(statement: &str, params: Params) -> QueryRequest {
        QueryRequest {
            statement: statement.into(),
            params,
            kind: RunKind::Run,
            ranked_origin: None,
            options: RunOptions::default(),
        }
    }

    fn secret_params() -> Params {
        Params::from([
            ("token".to_owned(), Value::String("hunter2-secret".into())),
            ("n".to_owned(), Value::Integer(7)),
        ])
    }

    fn rows(kept: u64) -> ResultSet {
        ResultSet {
            columns: Vec::new(),
            rows: Vec::new(),
            truncated: false,
            kept_rows: kept,
            total_rows: kept,
            query_kind: QueryKind::Read,
            timings: Timings::default(),
            plan: None,
            notifications: Vec::new(),
        }
    }

    fn result(params: Params) -> QueryResult {
        QueryResult {
            request: request("RETURN $token AS t, $n AS n", params),
            output: QueryOutput::Rows(rows(12)),
            took: Duration::from_millis(41),
            snapshot_at: SystemTime::UNIX_EPOCH,
        }
    }

    fn failure(error: SessionError) -> QueryFailure {
        QueryFailure {
            request: request("RETURN $token", secret_params()),
            error,
            took: Duration::from_secs(2),
        }
    }

    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_765_000_000)
    }

    #[test]
    fn values_are_dropped_unless_kept_and_names_are_always_kept() {
        let result = result(secret_params());
        let entry = entry_for(Ok(&result), now(), false);
        assert_eq!(entry.parameter_names, ["n", "token"]);
        assert_eq!(entry.parameter_values, None);
        assert!(params_of(&entry).is_empty());

        let entry = entry_for(Ok(&result), now(), true);
        assert_eq!(entry.parameter_names, ["n", "token"]);
        let values = entry.parameter_values.as_ref().expect("values kept");
        assert_eq!(values.len(), 2);
        assert_eq!(params_of(&entry), secret_params());
    }

    #[test]
    fn a_finished_statement_keeps_its_rows_time_and_start() {
        let entry = entry_for(Ok(&result(Params::new())), now(), false);
        assert_eq!(entry.statement, "RETURN $token AS t, $n AS n");
        assert_eq!(entry.outcome, HistoryOutcome::Succeeded);
        assert_eq!(entry.rows, Some(12));
        assert_eq!(entry.duration, Duration::from_millis(41));
        assert_eq!(entry.at, now() - Duration::from_millis(41));
        assert_eq!(entry_words(&entry), "41 ms · 12 rows");
    }

    #[test]
    fn an_explain_has_no_rows() {
        let mut explained = result(Params::new());
        explained.request.kind = RunKind::Explain;
        explained.output = QueryOutput::Plan(Explained {
            plan: crate::result::Plan {
                statement: "RETURN 1".into(),
                root: crate::result::Operator {
                    id: 0,
                    name: "ProduceResults".into(),
                    details: String::new(),
                    identifiers: Vec::new(),
                    estimated_rows: None,
                    actual_rows: None,
                    db_hits: None,
                    time_ns: None,
                    children: Vec::new(),
                },
            },
            notifications: Vec::new(),
            query_kind: QueryKind::Read,
        });
        let entry = entry_for(Ok(&explained), now(), false);
        assert_eq!(entry.rows, None);
        assert_eq!(entry_words(&entry), "41 ms");
    }

    #[test]
    fn outcomes_come_from_the_typed_error() {
        let cancelled = entry_for(Err(&failure(SessionError::Cancelled)), now(), false);
        assert_eq!(cancelled.outcome, HistoryOutcome::Cancelled);
        assert_eq!(entry_words(&cancelled), "2.0 s · Stopped");

        let timed_out = SessionError::TimedOut {
            limit: Duration::from_secs(2),
        };
        let timed_out = entry_for(Err(&failure(timed_out)), now(), false);
        assert_eq!(timed_out.outcome, HistoryOutcome::TimedOut);
        assert_eq!(entry_words(&timed_out), "2.0 s · Timed out");

        let rejected = SessionError::Rejected {
            reason: Rejection::Invalid,
            code: None,
            message: "Invalid input".into(),
            span: None,
        };
        let failed = entry_for(Err(&failure(rejected.clone())), now(), false);
        assert_eq!(
            failed.outcome,
            HistoryOutcome::Failed {
                message: rejected.to_string()
            }
        );
        assert_eq!(entry_words(&failed), "2.0 s · Failed");
        assert_eq!(failed.rows, None);
        assert_eq!(failed.at, now() - Duration::from_secs(2));

        let closed = entry_for(Err(&failure(SessionError::Closed)), now(), false);
        assert!(matches!(closed.outcome, HistoryOutcome::Failed { .. }));
    }

    #[test]
    fn a_value_repeated_in_an_error_is_taken_out_unless_values_are_kept() {
        let error = SessionError::Rejected {
            reason: Rejection::Invalid,
            code: None,
            message: "expected an integer, got 'hunter2-secret'".into(),
            span: None,
        };
        let entry = entry_for(Err(&failure(error.clone())), now(), false);
        let HistoryOutcome::Failed { message } = &entry.outcome else {
            panic!("failed");
        };
        assert!(!message.contains("hunter2"), "{message}");
        assert!(message.contains("got '…'"), "{message}");

        let entry = entry_for(Err(&failure(error)), now(), true);
        let HistoryOutcome::Failed { message } = &entry.outcome else {
            panic!("failed");
        };
        assert!(message.contains("hunter2-secret"), "{message}");
    }

    #[test]
    fn params_of_gives_the_kept_values() {
        let entry = HistoryEntry {
            statement: "RETURN $a".into(),
            at: now(),
            duration: Duration::ZERO,
            rows: None,
            outcome: HistoryOutcome::Succeeded,
            parameter_names: vec!["a".into()],
            parameter_values: Some(vec![SavedParameter {
                name: "a".into(),
                value: Value::Integer(1),
            }]),
        };
        assert_eq!(
            params_of(&entry),
            Params::from([("a".to_owned(), Value::Integer(1))])
        );
    }

    #[test]
    fn search_matches_the_statement_and_parameter_names_case_ignored() {
        let entry = entry_for(Ok(&result(secret_params())), now(), false);
        assert!(matches(&entry, ""));
        assert!(matches(&entry, "   "));
        assert!(matches(&entry, "return"));
        assert!(matches(&entry, "AS T"));
        assert!(matches(&entry, "TOKEN"));
        assert!(!matches(&entry, "MATCH"));
        // A value is never searched: it may not be kept.
        assert!(!matches(&entry, "hunter2"));

        let other = HistoryEntry {
            statement: "MATCH (n) RETURN n".into(),
            ..entry.clone()
        };
        let entries = [entry, other];
        assert_eq!(filter(&entries, "match"), [1]);
        assert_eq!(filter(&entries, ""), [0, 1]);
    }

    #[test]
    fn rows_are_counted_in_words() {
        let mut entry = entry_for(Ok(&result(Params::new())), now(), false);
        entry.rows = Some(1);
        assert_eq!(entry_words(&entry), "41 ms · 1 row");
        entry.rows = Some(52_310);
        assert_eq!(entry_words(&entry), "41 ms · 52,310 rows");
    }

    #[test]
    fn the_first_line_stands_for_the_statement() {
        assert_eq!(first_line("RETURN 1"), "RETURN 1");
        assert_eq!(first_line("\n  MATCH (n)\n  RETURN n\n"), "MATCH (n) …");
        assert_eq!(first_line(""), "");
    }

    #[test]
    fn clock_text_is_hours_and_minutes() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(13 * 3600 + 58 * 60 + 30);
        assert_eq!(clock_text_at(at, 0), "13:58");
        assert_eq!(clock_text_at(at, 3600), "14:58");
        assert_eq!(clock_text_at(at, -14 * 3600), "23:58");
        assert_eq!(clock_text(at).len(), 5);
    }

    #[test]
    fn an_entry_from_another_day_shows_its_date() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_765_000_000); // 6 Dec 2025, 05:46 UTC
        let later = at + Duration::from_secs(3600);
        assert_eq!(when_text_at(at, 0, later, 0), "05:46");
        let next_day = at + Duration::from_secs(86_400);
        assert_eq!(when_text_at(at, 0, next_day, 0), "6 Dec 05:46");
        // Seven hours west of UTC it was still the day before.
        assert_eq!(when_text_at(at, -7 * 3600, later, -7 * 3600), "22:46");
        assert_eq!(when_text_at(at, -7 * 3600, next_day, 0), "5 Dec 22:46");
        assert!(!when_text(at, later).is_empty());
    }

    #[test]
    fn entries_recorded_while_loading_are_kept_once() {
        let first = entry_for(Ok(&result(Params::new())), now(), false);
        let mut second = first.clone();
        second.statement = "RETURN 2".into();
        // The store's copy keeps the start to the millisecond only.
        let mut stored = first.clone();
        stored.at = SystemTime::UNIX_EPOCH
            + Duration::from_millis(
                first
                    .at
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_millis() as u64,
            );
        let older = HistoryEntry {
            statement: "RETURN 0".into(),
            ..stored.clone()
        };
        let merged = merge_loaded(vec![stored, older], &[second.clone(), first]);
        let statements: Vec<_> = merged.iter().map(|e| e.statement.as_str()).collect();
        assert_eq!(
            statements,
            ["RETURN 2", "RETURN $token AS t, $n AS n", "RETURN 0"]
        );
    }

    #[test]
    fn the_identity_is_the_path_without_an_id() {
        let id = store_identity(&DatabaseRef::from_path("/nowhere/a.rl"));
        assert_eq!(id.path, std::path::Path::new("/nowhere/a.rl"));
        assert_eq!(id.store_id, None);
    }
}
