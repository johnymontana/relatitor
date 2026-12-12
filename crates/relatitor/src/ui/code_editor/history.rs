//! Undo and redo: a stack of edits, each a replacement that can be applied
//! backwards and forwards.
//!
//! Typing coalesces: an edit typed within [`COALESCE`] of the last one, inside
//! or at the end of the text that edit inserted, joins it, so one undo removes
//! a burst of typing. Input-method composition joins the same way, and so do
//! consecutive Backspaces or Deletes. Moving the cursor, or any edit that is
//! not typing (paste, cut, indent, comment, a programmatic change), starts a
//! new entry.

use std::ops::Range;
use std::time::{Duration, Instant};

use super::buffer::Change;

/// How long after one typed edit the next still joins it.
pub const COALESCE: Duration = Duration::from_secs(1);

/// The most edits kept; the oldest go first.
pub const CAPACITY: usize = 1_000;

/// One undoable edit: at `start`, `removed` was replaced by `inserted`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub removed: String,
    pub inserted: String,
    /// The selection before the edit, restored by undo.
    pub selection_before: Range<usize>,
    /// The selection after the edit, restored by redo.
    pub selection_after: Range<usize>,
    /// When the edit was made, and whether it was typed, for coalescing.
    at: Instant,
    typed: bool,
}

impl Edit {
    /// The edit `change` made, with the selections around it.
    pub fn new(
        change: Change,
        selection_before: Range<usize>,
        selection_after: Range<usize>,
        typed: bool,
        at: Instant,
    ) -> Self {
        Self {
            start: change.start,
            removed: change.removed,
            inserted: change.inserted,
            selection_before,
            selection_after,
            at,
            typed,
        }
    }

    /// The bytes the inserted text covers after the edit.
    pub fn inserted_range(&self) -> Range<usize> {
        self.start..self.start + self.inserted.len()
    }

    /// The bytes the removed text covers before the edit.
    pub fn removed_range(&self) -> Range<usize> {
        self.start..self.start + self.removed.len()
    }

    /// Folds `next`, made right after this edit, into it when both were typed
    /// close together and `next` only touches what this one inserted, or
    /// continues this one's deletion. Returns `next` back when it does not.
    fn absorb(&mut self, next: Edit) -> Result<(), Edit> {
        if !(self.typed && next.typed) || next.at.duration_since(self.at) > COALESCE {
            return Err(next);
        }
        let inside = self.inserted_range();
        let touched = next.removed_range();
        if inside.start <= touched.start && touched.end <= inside.end {
            // Typing at the end, composing, or deleting what was just typed.
            let from = touched.start - inside.start;
            self.inserted
                .replace_range(from..from + next.removed.len(), &next.inserted);
        } else if self.inserted.is_empty() && next.inserted.is_empty() {
            if touched.end == self.start {
                // Backspace again: the removed text grows to the left.
                self.removed.insert_str(0, &next.removed);
                self.start = next.start;
            } else if touched.start == self.start {
                // Delete again: it grows to the right.
                self.removed.push_str(&next.removed);
            } else {
                return Err(next);
            }
        } else {
            return Err(next);
        }
        self.selection_after = next.selection_after;
        self.at = next.at;
        Ok(())
    }
}

/// The undo and redo stacks.
#[derive(Debug, Default)]
pub struct UndoStack {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// The next edit starts a new entry even if it could join the last.
    sealed: bool,
}

impl UndoStack {
    /// Records `edit`, joining it to the last one when it continues it. A new
    /// edit clears the redo stack.
    pub fn push(&mut self, edit: Edit) {
        self.redo.clear();
        let edit = match self.undo.last_mut() {
            Some(last) if !self.sealed => match last.absorb(edit) {
                Ok(()) => return,
                Err(edit) => edit,
            },
            _ => edit,
        };
        self.sealed = false;
        self.undo.push(edit);
        if self.undo.len() > CAPACITY {
            self.undo.remove(0);
        }
    }

    /// Makes the next edit start a new entry: the cursor moved.
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    /// The edit to undo, moved to the redo stack.
    pub fn undo(&mut self) -> Option<Edit> {
        let edit = self.undo.pop()?;
        self.redo.push(edit.clone());
        self.sealed = true;
        Some(edit)
    }

    /// The edit to redo, moved back to the undo stack.
    pub fn redo(&mut self) -> Option<Edit> {
        let edit = self.redo.pop()?;
        self.undo.push(edit.clone());
        self.sealed = true;
        Some(edit)
    }

    /// The number of entries that can be undone.
    pub fn len(&self) -> usize {
        self.undo.len()
    }
}
