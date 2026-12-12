//! The seam for the editor's completion (issue #22): called once when a Query
//! tab makes its editor, with the database it edits for. Completion will read
//! the schema from `db.catalog()` here. Empty until then.

use gpui::Context;
use relatitor_core::shell::OpenDatabase;

use crate::ui::code_editor::CodeEditor;

pub fn configure(editor: &mut CodeEditor, db: &OpenDatabase, cx: &mut Context<CodeEditor>) {
    let _ = (editor, db, cx);
}
