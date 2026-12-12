//! The toolbar's guardrails (ADR-0031, ADR-0048): a statement timeout that is
//! always on, a row limit that only trims what is kept and shown, and the
//! namespace. Safe mode belongs to the session, since changing it opens the
//! store again ([`Session::set_safe_mode`](crate::session::Session::set_safe_mode)).
//!
//! The row limit is either the first N rows or all of them
//! ([`RowLimit::All`]). With all rows no row is dropped, and memory use is then
//! bounded only by the statement timeout ([`ALL_ROWS_NOTE`]).

use std::fmt;
use std::time::Duration;

use crate::result::group_thousands;
use crate::session::{Namespace, RunOptions};
use crate::settings::{DatabaseGuardrails, Guardrails, RememberedRowLimit};

/// The timeouts the timeout pill offers.
pub const TIMEOUT_PRESETS: [Duration; 4] = [
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(300),
];

/// The row limits the row limit pill offers.
pub const ROW_LIMIT_PRESETS: [usize; 4] = [100, 1_000, 10_000, 100_000];

/// The line under the All rows choice. It names what bounds memory then, and
/// calls nothing protection (ADR-0048).
pub const ALL_ROWS_NOTE: &str =
    "All rows: nothing is dropped, and memory use is then bounded only by the statement timeout.";

/// How many rows of a result are kept and shown. A display limit, never
/// protection (ADR-0048): the engine produces every row either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowLimit {
    /// Keep the first `n` rows; more than zero, at most [`MAX_ROW_LIMIT`].
    First(usize),
    /// Keep every row.
    All,
}

impl RowLimit {
    /// The limit a new Query tab starts with.
    pub const DEFAULT: Self = Self::First(1_000);

    /// The most rows kept, or `None` to keep every row: what
    /// [`RunOptions::row_limit`] takes.
    pub fn kept(self) -> Option<usize> {
        match self {
            Self::First(n) => Some(n),
            Self::All => None,
        }
    }
}

/// The longest timeout allowed.
pub const MAX_TIMEOUT: Duration = Duration::from_secs(3600);

/// The largest row limit allowed.
pub const MAX_ROW_LIMIT: usize = 1_000_000;

/// The guardrails of one Query tab. The timeout is always on: there is no
/// way to build these without one (ADR-0048).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryGuardrails {
    /// More than zero, at most [`MAX_TIMEOUT`].
    pub timeout: Duration,
    /// A display limit: the engine still produces every row.
    pub row_limit: RowLimit,
    pub namespace: Namespace,
}

impl Default for QueryGuardrails {
    fn default() -> Self {
        Self::from_defaults(&Guardrails::default())
    }
}

/// Why a guardrail value was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardrailError {
    /// No timeout, or zero: the timeout cannot be removed (ADR-0048).
    TimeoutRequired,
    /// The text is not a length of time.
    NotADuration,
    /// Longer than [`MAX_TIMEOUT`].
    TooLong,
    /// No row limit, or zero.
    RowLimitRequired,
    /// The text is not a whole number.
    NotACount,
    /// More than [`MAX_ROW_LIMIT`].
    TooManyRows,
}

impl fmt::Display for GuardrailError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimeoutRequired => {
                f.write_str("A statement always has a timeout. Give a length, such as 30 s.")
            }
            Self::NotADuration => f.write_str("Give a length such as 45, 45 s or 2 min."),
            Self::TooLong => write!(f, "The longest timeout is {}.", duration_text(MAX_TIMEOUT)),
            Self::RowLimitRequired => f.write_str("Give a number of rows, 1 or more."),
            Self::NotACount => f.write_str("Give a whole number of rows, such as 1,000."),
            Self::TooManyRows => write!(
                f,
                "At most {} rows can be shown.",
                group_thousands(MAX_ROW_LIMIT)
            ),
        }
    }
}

impl std::error::Error for GuardrailError {}

impl QueryGuardrails {
    /// The guardrails a new Query tab starts with, from the saved defaults. A
    /// zero or missing timeout becomes the default 30 s and a zero row limit
    /// the default 1,000: the timeout is never off. All rows is chosen in the
    /// pill and not remembered here. Values past the largest allowed are brought down to it.
    pub fn from_defaults(defaults: &Guardrails) -> Self {
        let fallback = Guardrails::default();
        let row_limit = if defaults.row_limit == 0 {
            fallback.row_limit
        } else {
            defaults.row_limit
        };
        Self {
            timeout: defaults.timeout().min(MAX_TIMEOUT),
            row_limit: RowLimit::First((row_limit as usize).min(MAX_ROW_LIMIT)),
            namespace: Namespace::Data,
        }
    }

    /// The options a statement runs with, with the session's `safe_mode` so
    /// the store is not opened again. The timeout is always `Some`.
    pub fn run_options(&self, safe_mode: bool) -> RunOptions {
        RunOptions {
            timeout: Some(self.timeout),
            row_limit: self.row_limit.kept(),
            safe_mode,
            namespace: self.namespace,
        }
    }

    /// The same guardrails with timeout `d`, if it is allowed.
    pub fn with_timeout(self, d: Duration) -> Result<Self, GuardrailError> {
        if d.is_zero() {
            Err(GuardrailError::TimeoutRequired)
        } else if d > MAX_TIMEOUT {
            Err(GuardrailError::TooLong)
        } else {
            Ok(Self { timeout: d, ..self })
        }
    }

    /// The same guardrails with row limit `limit`, if it is allowed. All rows
    /// is always allowed; the first N rows needs N from 1 to
    /// [`MAX_ROW_LIMIT`].
    pub fn with_row_limit(self, limit: RowLimit) -> Result<Self, GuardrailError> {
        match limit {
            RowLimit::First(0) => Err(GuardrailError::RowLimitRequired),
            RowLimit::First(n) if n > MAX_ROW_LIMIT => Err(GuardrailError::TooManyRows),
            _ => Ok(Self {
                row_limit: limit,
                ..self
            }),
        }
    }

    /// The same guardrails in `namespace`.
    pub fn with_namespace(self, namespace: Namespace) -> Self {
        Self { namespace, ..self }
    }

    /// The same guardrails with the timeout and row limit chosen for a
    /// database (issues #276, #321). A pill that is `None` was not changed
    /// there and keeps this value, which comes from the defaults. The timeout
    /// stays on (ADR-0048): a zero one keeps this timeout, and one past
    /// [`MAX_TIMEOUT`] is brought down to it. A zero row limit keeps this
    /// one, and one past [`MAX_ROW_LIMIT`] is brought down to it. The
    /// namespace is not remembered and is kept; safe mode belongs to the
    /// session.
    pub fn with_remembered(self, saved: &DatabaseGuardrails) -> Self {
        let timeout = match saved.timeout {
            Some(timeout) if !timeout.is_zero() => timeout.min(MAX_TIMEOUT),
            _ => self.timeout,
        };
        let row_limit = match saved.row_limit {
            Some(RememberedRowLimit::All) => RowLimit::All,
            Some(RememberedRowLimit::First(0)) | None => self.row_limit,
            Some(RememberedRowLimit::First(n)) => RowLimit::First(
                usize::try_from(n)
                    .unwrap_or(MAX_ROW_LIMIT)
                    .min(MAX_ROW_LIMIT),
            ),
        };
        Self {
            timeout,
            row_limit,
            ..self
        }
    }

    /// Records `pill` as it is now in `saved`, the pills chosen for a
    /// database (issue #321): the timeout or row limit from these guardrails,
    /// safe mode from the session's `safe_mode`. The other pills are left as
    /// they are, so one never changed keeps following the defaults.
    pub fn remember(&self, pill: GuardrailPill, safe_mode: bool, saved: &mut DatabaseGuardrails) {
        match pill {
            GuardrailPill::Timeout => saved.timeout = Some(self.timeout),
            GuardrailPill::SafeMode => saved.safe_mode = Some(safe_mode),
            GuardrailPill::RowLimit => {
                saved.row_limit = Some(match self.row_limit {
                    RowLimit::First(n) => RememberedRowLimit::First(n as u64),
                    RowLimit::All => RememberedRowLimit::All,
                });
            }
        }
    }
}

/// One of the guardrail pills remembered per database (issue #321). The
/// namespace is not one: it is not remembered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GuardrailPill {
    /// The statement timeout.
    Timeout,
    /// Safe mode, which belongs to the session.
    SafeMode,
    /// The row limit.
    RowLimit,
}

/// The timeout `text` gives: `45` (seconds), `45 s`, `500 ms`, `2 min` or
/// `1 h`. Empty or zero is refused: the timeout cannot be removed.
pub fn parse_timeout(text: &str) -> Result<Duration, GuardrailError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(GuardrailError::TimeoutRequired);
    }
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    if number.is_empty() {
        return Err(GuardrailError::NotADuration);
    }
    let Ok(count) = number.parse::<u64>() else {
        // More digits than fit is longer than any timeout.
        return Err(GuardrailError::TooLong);
    };
    let millis_per = match unit.trim().to_ascii_lowercase().as_str() {
        "ms" => 1,
        "" | "s" | "sec" | "secs" | "second" | "seconds" => 1_000,
        "m" | "min" | "mins" | "minute" | "minutes" => 60_000,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3_600_000,
        _ => return Err(GuardrailError::NotADuration),
    };
    let millis = count
        .checked_mul(millis_per)
        .ok_or(GuardrailError::TooLong)?;
    let duration = Duration::from_millis(millis);
    QueryGuardrails::default()
        .with_timeout(duration)
        .map(|g| g.timeout)
}

/// The row limit `text` gives, such as `1000` or `1,000`. Zero, empty and
/// more than [`MAX_ROW_LIMIT`] are refused. All rows is a choice of its own,
/// not typed.
pub fn parse_row_limit(text: &str) -> Result<usize, GuardrailError> {
    let digits: String = text
        .trim()
        .chars()
        .filter(|c| !matches!(c, ',' | '_' | ' ' | '\u{a0}' | '\u{202f}'))
        .collect();
    if digits.is_empty() {
        return Err(GuardrailError::RowLimitRequired);
    }
    if !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(GuardrailError::NotACount);
    }
    let Ok(n) = digits.parse::<usize>() else {
        return Err(GuardrailError::TooManyRows);
    };
    QueryGuardrails::default()
        .with_row_limit(RowLimit::First(n))
        .map(|_| n)
}

/// A length of time in short words: `500 ms`, `30 s`, `2 min`, `1 h`, or
/// `90 s` when it is not a whole number of minutes.
pub fn duration_text(d: Duration) -> String {
    let millis = d.as_millis();
    if !millis.is_multiple_of(1_000) {
        return format!("{millis} ms");
    }
    let secs = d.as_secs();
    if secs != 0 && secs.is_multiple_of(3_600) {
        format!("{} h", secs / 3_600)
    } else if secs != 0 && secs.is_multiple_of(60) {
        format!("{} min", secs / 60)
    } else {
        format!("{secs} s")
    }
}

/// The timeout pill's words: `Timeout 30 s`.
pub fn timeout_label(d: Duration) -> String {
    format!("Timeout {}", duration_text(d))
}

/// The row limit pill's words: `Show first 1,000 rows` or `Show all rows`. A
/// display limit, never described as protection (ADR-0048).
pub fn row_limit_label(limit: RowLimit) -> String {
    match limit {
        RowLimit::First(n) => {
            let rows = if n == 1 { "row" } else { "rows" };
            format!("Show first {} {rows}", group_thousands(n))
        }
        RowLimit::All => "Show all rows".to_owned(),
    }
}

#[cfg(test)]
mod remembered_tests {
    use super::*;

    fn saved(timeout: Duration, row_limit: RememberedRowLimit) -> DatabaseGuardrails {
        DatabaseGuardrails {
            timeout: Some(timeout),
            safe_mode: Some(false),
            row_limit: Some(row_limit),
        }
    }

    #[test]
    fn remembered_guardrails_round_trip() {
        let base = QueryGuardrails::default().with_namespace(Namespace::Ontologies);
        for row_limit in [RowLimit::All, RowLimit::First(250), RowLimit::DEFAULT] {
            for safe_mode in [false, true] {
                let chosen = base
                    .with_timeout(Duration::from_secs(45))
                    .unwrap()
                    .with_row_limit(row_limit)
                    .unwrap();
                let mut remembered = DatabaseGuardrails::default();
                for pill in [
                    GuardrailPill::Timeout,
                    GuardrailPill::SafeMode,
                    GuardrailPill::RowLimit,
                ] {
                    chosen.remember(pill, safe_mode, &mut remembered);
                }
                assert_eq!(remembered.safe_mode, Some(safe_mode));
                assert_eq!(
                    QueryGuardrails::default()
                        .with_namespace(Namespace::Ontologies)
                        .with_remembered(&remembered),
                    chosen
                );
            }
        }
    }

    #[test]
    fn remember_records_only_its_pill() {
        let chosen = QueryGuardrails::default()
            .with_timeout(Duration::from_secs(45))
            .unwrap()
            .with_row_limit(RowLimit::All)
            .unwrap();

        let mut saved = DatabaseGuardrails::default();
        chosen.remember(GuardrailPill::Timeout, true, &mut saved);
        assert_eq!(
            saved,
            DatabaseGuardrails {
                timeout: Some(Duration::from_secs(45)),
                ..DatabaseGuardrails::default()
            }
        );

        let mut saved = DatabaseGuardrails::default();
        chosen.remember(GuardrailPill::SafeMode, true, &mut saved);
        assert_eq!(
            saved,
            DatabaseGuardrails {
                safe_mode: Some(true),
                ..DatabaseGuardrails::default()
            }
        );

        let mut saved = DatabaseGuardrails::default();
        chosen.remember(GuardrailPill::RowLimit, true, &mut saved);
        assert_eq!(
            saved,
            DatabaseGuardrails {
                row_limit: Some(RememberedRowLimit::All),
                ..DatabaseGuardrails::default()
            }
        );

        // A pill already saved is kept when another is recorded.
        chosen.remember(GuardrailPill::Timeout, false, &mut saved);
        assert_eq!(saved.row_limit, Some(RememberedRowLimit::All));
        assert_eq!(saved.timeout, Some(Duration::from_secs(45)));
        assert_eq!(saved.safe_mode, None);
    }

    #[test]
    fn each_remembered_pill_alone_leaves_the_others_from_the_defaults() {
        let base = QueryGuardrails::from_defaults(&Guardrails {
            timeout_secs: 20,
            safe_mode: true,
            row_limit: 250,
        });
        assert_eq!(base.with_remembered(&DatabaseGuardrails::default()), base);

        let timeout = base.with_remembered(&DatabaseGuardrails {
            timeout: Some(Duration::from_secs(45)),
            ..DatabaseGuardrails::default()
        });
        assert_eq!(timeout.timeout, Duration::from_secs(45));
        assert_eq!(timeout.row_limit, RowLimit::First(250));

        let rows = base.with_remembered(&DatabaseGuardrails {
            row_limit: Some(RememberedRowLimit::First(5)),
            ..DatabaseGuardrails::default()
        });
        assert_eq!(rows.timeout, Duration::from_secs(20));
        assert_eq!(rows.row_limit, RowLimit::First(5));

        // Safe mode belongs to the session: the toolbar's values are kept.
        let safe = base.with_remembered(&DatabaseGuardrails {
            safe_mode: Some(false),
            ..DatabaseGuardrails::default()
        });
        assert_eq!(safe, base);
    }

    #[test]
    fn remembered_guardrails_keep_the_timeout_on_and_bounded() {
        let base = QueryGuardrails::default();
        let zero = base.with_remembered(&saved(Duration::ZERO, RememberedRowLimit::First(0)));
        assert_eq!(zero.timeout, base.timeout, "a zero timeout is never used");
        assert!(!zero.timeout.is_zero());
        assert_eq!(zero.row_limit, base.row_limit);

        let huge = base.with_remembered(&saved(
            Duration::from_secs(1_000_000),
            RememberedRowLimit::First(u64::MAX),
        ));
        assert_eq!(huge.timeout, MAX_TIMEOUT);
        assert_eq!(huge.row_limit, RowLimit::First(MAX_ROW_LIMIT));

        let all = base.with_remembered(&saved(Duration::from_secs(5), RememberedRowLimit::All));
        assert_eq!(all.row_limit, RowLimit::All);
        assert_eq!(all.timeout, Duration::from_secs(5));
        assert_eq!(all.run_options(true).timeout, Some(Duration::from_secs(5)));
        assert_eq!(all.namespace, base.namespace, "the namespace is kept");
    }
}
