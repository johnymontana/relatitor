//! Export CSV and Export JSON: the kept rows, in the order shown, written to a
//! file the person picks in the system's save dialog.
//!
//! The text is made by the core (`relatitor_core::result::table::to_csv` and
//! `to_json`), with `\n` line ends on every platform, and written off the UI
//! thread. What happened goes to the status bar with an icon and words: the
//! rows written and the file's name, or why it could not be written.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AppContext as _, Context};
use relatitor_core::result::ResultSet;
use relatitor_core::result::table::{to_csv, to_json};

use crate::icons::Icon;
use crate::shell::StatusMessage;
use crate::ui::pill::PillTone;

use super::{ResultTable, rows_words};

/// The file formats a result exports to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// As `relate query --csv` writes it.
    Csv,
    /// An array of objects keyed by column, each value typed as the Raw tab
    /// shows it.
    Json,
}

impl ExportFormat {
    /// The name the save dialog suggests.
    pub fn suggested_name(self) -> &'static str {
        match self {
            Self::Csv => "result.csv",
            Self::Json => "result.json",
        }
    }

    /// `CSV` or `JSON`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
        }
    }
}

/// The file's contents: the rows `order` names, in that order. Ends in `\n`.
pub fn contents(format: ExportFormat, result: &ResultSet, order: &[usize]) -> String {
    match format {
        ExportFormat::Csv => to_csv(result, order),
        ExportFormat::Json => {
            let mut text = serde_json::to_string_pretty(&to_json(result, order))
                .expect("JSON values always serialize");
            text.push('\n');
            text
        }
    }
}

/// Writes the file. Returns how many rows it holds.
pub fn write(
    path: &Path,
    format: ExportFormat,
    result: &ResultSet,
    order: &[usize],
) -> std::io::Result<usize> {
    std::fs::write(path, contents(format, result, order))?;
    Ok(order.len())
}

/// The status bar's words for an export to `path`: the rows written, or why
/// it failed.
pub fn outcome_message(
    format: ExportFormat,
    path: &Path,
    outcome: &std::io::Result<usize>,
) -> StatusMessage {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    match outcome {
        Ok(rows) => StatusMessage {
            text: format!(
                "Exported {} as {} to {name}",
                rows_words(*rows),
                format.word()
            )
            .into(),
            icon: Icon::Check,
            tone: PillTone::Confirmed,
        },
        Err(err) => StatusMessage {
            text: format!("Could not export {} to {name}: {err}", format.word()).into(),
            icon: Icon::Warning,
            tone: PillTone::Danger,
        },
    }
}

/// The folder the save dialog opens in: the home folder, or the current one.
fn start_folder() -> PathBuf {
    std::env::home_dir()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

/// Asks where to save, then writes the kept rows there off the UI thread.
pub(super) fn start(table: &ResultTable, format: ExportFormat, cx: &mut Context<ResultTable>) {
    let result: Arc<ResultSet> = table.result.clone();
    let order: Vec<usize> = table.order.to_vec();
    save(
        format,
        cx,
        move |path| write(path, format, &result, &order),
        |table, message, cx| {
            table.tell(message, cx);
        },
    );
}

/// Query and Fleet both capture the reviewed rows before opening the
/// dialog. Cancellation skips the writer and leaves the status untouched.
pub(in crate::shell) fn save<T: 'static>(
    format: ExportFormat,
    cx: &mut Context<T>,
    write_file: impl FnOnce(&Path) -> std::io::Result<usize> + Send + 'static,
    tell: impl FnOnce(&mut T, StatusMessage, &mut Context<T>) + 'static,
) {
    let chosen = cx.prompt_for_new_path(&start_folder(), Some(format.suggested_name()));
    cx.spawn(async move |this, cx| {
        let path = match chosen.await {
            Ok(Ok(Some(path))) => path,
            Ok(Ok(None)) | Err(_) => return,
            Ok(Err(err)) => {
                let message = StatusMessage {
                    text: format!("Could not open the save dialog: {err}").into(),
                    icon: Icon::Warning,
                    tone: PillTone::Danger,
                };
                this.update(cx, |view, cx| tell(view, message, cx)).ok();
                return;
            }
        };
        let written = path.clone();
        let outcome = cx
            .background_spawn(async move { write_file(&written) })
            .await;
        let message = outcome_message(format, &path, &outcome);
        this.update(cx, |view, cx| tell(view, message, cx)).ok();
    })
    .detach();
}
