//! Serialize the kept Query rows in the displayed order.

use std::path::Path;
use std::sync::Arc;

use gpui::Context;
use relatitor_core::result::ResultSet;
use relatitor_core::result::table::{to_csv, to_json};

use crate::shell::export::{ExportFormat, save};

use super::ResultTable;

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
