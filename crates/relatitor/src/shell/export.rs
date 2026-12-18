//! Save a captured result off the UI thread and report the outcome.

use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context};
use relatitor_core::result::rows_words;

use crate::icons::Icon;
use crate::ui::pill::PillTone;

use super::StatusMessage;

/// The file formats a result exports to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// As `relate query --csv` writes it.
    Csv,
    /// Typed result values.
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
